pub mod datatourisme;
pub mod geocode;
pub mod overpass;
pub mod places;

use crate::{
    campsite::{Campsite, MatchedCampsite, match_campsites_to_track},
    checked::RadiusKm,
    gpx::GpxTrack,
};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct QueryOutcome {
    pub matches: Vec<MatchedCampsite>,
    pub overpass_count: usize,
    pub datatourisme_used: bool,
    pub warning: Option<String>,
}

pub(crate) struct SourceEndpoints<'a> {
    pub overpass: &'a [&'a str],
    pub reverse: &'a [&'a str],
}

pub fn query_track_campsites(
    track: &GpxTrack,
    radius: RadiusKm,
    exclude_campervan_only: bool,
    datatourisme: &[Campsite],
    overpass_cache_dir: &Path,
    force_refresh: bool,
) -> Result<QueryOutcome, String> {
    query_track_campsites_with_endpoints(
        SourceEndpoints {
            overpass: &overpass::OVERPASS_ENDPOINTS,
            reverse: &geocode::REVERSE_ENDPOINTS,
        },
        track,
        radius,
        exclude_campervan_only,
        datatourisme,
        overpass_cache_dir,
        force_refresh,
    )
}

pub(crate) fn query_track_campsites_with_endpoints(
    endpoints: SourceEndpoints<'_>,
    track: &GpxTrack,
    radius: RadiusKm,
    exclude_campervan_only: bool,
    datatourisme: &[Campsite],
    overpass_cache_dir: &Path,
    force_refresh: bool,
) -> Result<QueryOutcome, String> {
    let overpass_res = overpass::fetch_corridor_from_endpoints(
        endpoints.overpass,
        track,
        radius,
        overpass_cache_dir,
        force_refresh,
    );

    let datatourisme_used = !datatourisme.is_empty() && track.bbox.overlaps_france();
    let mut combined = Vec::new();
    let mut overpass_count = 0;
    let mut warning = None;

    match overpass_res {
        Ok(campsites) => {
            overpass_count = campsites.len();
            combined.extend(campsites);
        }
        Err(err) => {
            if datatourisme_used {
                warning = Some(format!(
                    "OpenStreetMap unavailable ({err}); showing DATAtourisme France cache."
                ));
            } else {
                return Err(err);
            }
        }
    }

    if datatourisme_used {
        combined.extend(
            datatourisme
                .iter()
                .filter(|c| track.bbox.contains_padded(c.lat, c.lon, radius.get() + 0.5))
                .cloned(),
        );
    }

    let mut matches =
        match_campsites_to_track(combined, track, radius.get(), exclude_campervan_only);
    if track.bbox.overlaps_france() {
        geocode::fill_missing_french_addresses_from_endpoints(endpoints.reverse, &mut matches);
    }

    Ok(QueryOutcome {
        matches,
        overpass_count,
        datatourisme_used,
        warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campsite::{DataSource, MonthDay, OpenStatus},
        export,
        gpx::parse_gpx,
        sources::datatourisme::{DataTourismeCache, sync_datatourisme_from_url},
    };
    use flate2::{Compression, write::GzEncoder};
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };

    struct MockServer {
        base_url: String,
        overpass_hits: Arc<AtomicUsize>,
        ban_hits: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let addr = self.base_url.trim_start_matches("http://");
            let _ = TcpStream::connect(addr);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn read_http_request(stream: &mut TcpStream) -> Option<(String, String)> {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp).ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_len = header_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut tmp).ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
        Some((header_str, body))
    }

    fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }

    fn spawn_mock_server(
        dt_gz: Vec<u8>,
        overpass_json: String,
        overpass_fail: bool,
        ban_csv: String,
    ) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let overpass_hits = Arc::new(AtomicUsize::new(0));
        let ban_hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let ov_hits = overpass_hits.clone();
        let bn_hits = ban_hits.clone();
        let stop_flag = stop.clone();

        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                let Some((headers, body)) = read_http_request(&mut stream) else {
                    continue;
                };
                let first_line = headers.lines().next().unwrap_or("");
                if first_line.starts_with("GET /datatourisme/lieux.json.gz ") {
                    write_response(&mut stream, "200 OK", "application/gzip", &dt_gz);
                } else if first_line.starts_with("POST /overpass ") {
                    ov_hits.fetch_add(1, Ordering::SeqCst);
                    assert!(
                        headers
                            .to_ascii_lowercase()
                            .contains("accept: application/json"),
                        "Overpass requests must send Accept: application/json"
                    );
                    assert!(
                        body.contains("data="),
                        "Overpass request must send form data"
                    );
                    if overpass_fail {
                        write_response(
                            &mut stream,
                            "503 Service Unavailable",
                            "text/plain",
                            b"down",
                        );
                    } else {
                        write_response(
                            &mut stream,
                            "200 OK",
                            "application/json",
                            overpass_json.as_bytes(),
                        );
                    }
                } else if first_line.starts_with("POST /ban/reverse/csv/ ") {
                    bn_hits.fetch_add(1, Ordering::SeqCst);
                    assert!(body.contains("id,lon,lat\n"));
                    write_response(
                        &mut stream,
                        "200 OK",
                        "text/csv; charset=utf-8",
                        ban_csv.as_bytes(),
                    );
                } else {
                    write_response(&mut stream, "404 Not Found", "text/plain", b"not found");
                }
            }
        });

        MockServer {
            base_url: format!("http://{addr}"),
            overpass_hits,
            ban_hits,
            stop,
            handle: Some(handle),
        }
    }

    fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(raw).unwrap();
        enc.finish().unwrap()
    }

    const LOIRE_GPX: &str = r#"<gpx version="1.1"><trk><name>Loire E2E</name><trkseg>
        <trkpt lat="47.5200" lon="1.2000"/>
        <trkpt lat="47.5200" lon="1.3500"/>
    </trkseg></trk></gpx>"#;

    #[test]
    fn e2e_pipeline_syncs_datatourisme_caches_overpass_geocodes_ban_and_exports() {
        let dt_json = r#"{
          "@context": { "@vocab": "https://www.datatourisme.fr/ontology/core#" },
          "@graph": [
            {
              "@id": "https://data.datatourisme.fr/1/cedres",
              "@type": ["Accommodation", "Camping", "CampingAndCaravanning"],
              "rdfs:label": { "@value": "Camping des Cèdres", "@language": "fr" },
              "hasContact": { "schema:telephone": ["02 54 20 46 96"] },
              "isLocatedAt": {
                "schema:geo": { "schema:latitude": 47.5180, "schema:longitude": 1.2481 },
                "schema:address": {
                  "schema:streetAddress": ["10 Rue du Bac"],
                  "schema:postalCode": "41150",
                  "schema:addressLocality": "Chaumont-sur-Loire"
                },
                "schema:openingHoursSpecification": {
                  "schema:validFrom": { "@value": "2027-04-15T00:00:00+02:00", "@type": "xsd:dateTime" },
                  "schema:validThrough": { "@value": "2027-10-15T23:59:59+02:00", "@type": "xsd:dateTime" }
                }
              },
              "hasReview": { "hasReviewValue": { "@id": "kb:ScaleRating_3etoiles" } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/natural-area",
              "@type": ["Accommodation", "https://www.datatourisme.fr/ontology/core#NaturalArea"],
              "rdfs:label": { "@value": "Aire Naturelle du Fleuve", "@language": "fr" },
              "hasContact": { "schema:telephone": "+33 2 54 00 11 22" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 47.5220, "schema:longitude": 1.3200 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/naturist",
              "@type": ["Accommodation", "Camping"],
              "rdfs:label": { "@value": "Camping Naturiste Interdit", "@language": "fr" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 47.5200, "schema:longitude": 1.2800 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/gite",
              "@type": ["Accommodation", "GroupLodging"],
              "rdfs:label": { "@value": "Gîte de la Loire", "@language": "fr" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 47.5200, "schema:longitude": 1.2900 } }
            }
          ]
        }"#;

        let overpass_json = r#"{
          "elements": [
            {
              "type": "way",
              "id": 101,
              "center": { "lat": 47.5180, "lon": 1.2481 },
              "tags": {
                "tourism": "camp_site",
                "name": "Camping des Cèdres",
                "tents": "yes"
              }
            },
            {
              "type": "node",
              "id": 102,
              "lat": 47.5210,
              "lon": 1.2800,
              "tags": {
                "tourism": "camp_site",
                "name": "Camping de la Plage",
                "phone": "+33 2 54 99 88 77"
              }
            },
            {
              "type": "node",
              "id": 103,
              "lat": 47.5210,
              "lon": 1.2600,
              "tags": {
                "tourism": "camp_site",
                "name": "Auberge de Jeunesse Blois"
              }
            },
            {
              "type": "node",
              "id": 104,
              "lat": 47.5210,
              "lon": 1.2700,
              "tags": {
                "tourism": "camp_site",
                "name": "Aire camping-car de Chaumont"
              }
            }
          ]
        }"#;

        let ban_csv = "\
id,lon,lat,result_longitude,result_latitude,result_distance,result_label,result_type,result_id,result_banId,result_housenumber,result_name,result_street,result_postcode,result_city,result_context,result_citycode,result_oldcitycode,result_oldcity,result_district,result_status
1,1.2800,47.5210,,,16,11 Rue de l’Embarcadère 41150 Valloire-sur-Cisse,housenumber,41055,ban1,11,11 Rue de l’Embarcadère,Rue de l’Embarcadère,41150,Valloire-sur-Cisse,\"41, Loir-et-Cher, Centre-Val de Loire\",41055,,,,ok
2,1.3200,47.5220,,,2400,Too Far 41150 Rilly,housenumber,41189,ban2,1,Too Far,Too Far,41150,Rilly,\"41, Loir-et-Cher\",41189,,,,ok
";

        let server = spawn_mock_server(
            gzip_bytes(dt_json.as_bytes()),
            overpass_json.to_owned(),
            false,
            ban_csv.to_owned(),
        );
        let tmp = tempfile::tempdir().unwrap();
        let dt_path = tmp.path().join("datatourisme.json");
        let ov_cache = tmp.path().join("overpass");

        let synced = sync_datatourisme_from_url(
            &format!("{}/datatourisme/lieux.json.gz", server.base_url),
            &dt_path,
            |_| {},
        )
        .unwrap();
        assert_eq!(synced.campsites.len(), 2);

        let reloaded = DataTourismeCache::load(&dt_path).expect("saved DATAtourisme cache on disk");
        assert_eq!(reloaded.campsites.len(), 2);

        let track = parse_gpx(LOIRE_GPX, "loire").unwrap();
        let ov_url = format!("{}/overpass", server.base_url);
        let ban_url = format!("{}/ban/reverse/csv/", server.base_url);

        let first = query_track_campsites_with_endpoints(
            SourceEndpoints {
                overpass: &[ov_url.as_str()],
                reverse: &[ban_url.as_str()],
            },
            &track,
            RadiusKm::default(),
            true,
            &reloaded.campsites,
            &ov_cache,
            false,
        )
        .unwrap();
        assert_eq!(server.overpass_hits.load(Ordering::SeqCst), 1);
        assert_eq!(server.ban_hits.load(Ordering::SeqCst), 1);
        assert!(first.datatourisme_used);
        assert_eq!(first.warning, None);
        assert_eq!(first.matches.len(), 3);

        let cedres = &first.matches[0].campsite;
        assert_eq!(cedres.name, "Camping des Cèdres");
        assert_eq!(cedres.source, DataSource::Merged);
        assert_eq!(cedres.phone.as_deref(), Some("+33 2 54 20 46 96"));
        assert_eq!(
            cedres.full_address().as_deref(),
            Some("10 Rue du Bac, 41150 Chaumont-sur-Loire")
        );
        assert_eq!(
            cedres.open_status_on(MonthDay::new(7, 1).unwrap()),
            OpenStatus::Open
        );
        assert_eq!(
            cedres.open_status_on(MonthDay::new(12, 25).unwrap()),
            OpenStatus::Closed
        );

        let plage = &first.matches[1].campsite;
        assert_eq!(plage.name, "Camping de la Plage");
        assert_eq!(
            plage.full_address().as_deref(),
            Some("11 Rue de l’Embarcadère, 41150 Valloire-sur-Cisse")
        );

        let natural = &first.matches[2].campsite;
        assert_eq!(natural.name, "Aire Naturelle du Fleuve");
        assert_eq!(
            natural.full_address(),
            None,
            "BAN matches beyond 1500 m must be ignored"
        );

        let cached = query_track_campsites_with_endpoints(
            SourceEndpoints {
                overpass: &[ov_url.as_str()],
                reverse: &[ban_url.as_str()],
            },
            &track,
            RadiusKm::default(),
            true,
            &reloaded.campsites,
            &ov_cache,
            false,
        )
        .unwrap();
        assert_eq!(
            server.overpass_hits.load(Ordering::SeqCst),
            1,
            "second query with same track and radius must read Overpass disk cache"
        );
        assert_eq!(cached.matches.len(), first.matches.len());

        let refreshed = query_track_campsites_with_endpoints(
            SourceEndpoints {
                overpass: &[ov_url.as_str()],
                reverse: &[ban_url.as_str()],
            },
            &track,
            RadiusKm::default(),
            true,
            &reloaded.campsites,
            &ov_cache,
            true,
        )
        .unwrap();
        assert_eq!(
            server.overpass_hits.load(Ordering::SeqCst),
            2,
            "force_refresh=true must bypass Overpass disk cache"
        );
        assert_eq!(refreshed.matches.len(), 3);

        for content in [
            export::to_csv(&refreshed.matches),
            export::to_gpx_waypoints(&track.name, &refreshed.matches),
            export::to_markdown(&track, 5.0, &refreshed.matches),
            export::to_json(&refreshed.matches),
        ] {
            assert!(content.contains("+33 2 54 20 46 96"));
            assert!(content.contains("10 Rue du Bac, 41150 Chaumont-sur-Loire"));
            assert!(content.contains("11 Rue de l’Embarcadère, 41150 Valloire-sur-Cisse"));
            assert!(content.contains("15 Apr – 15 Oct"));
            assert!(!content.contains("Naturiste"));
            assert!(!content.contains("Auberge"));
            assert!(!content.contains("Gîte"));
            assert!(!content.contains("camping-car"));
        }
    }

    #[test]
    fn e2e_overpass_outage_falls_back_to_datatourisme_in_france_and_errors_abroad() {
        let dt_json = r#"{
          "@graph": [{
            "@id": "https://data.datatourisme.fr/1/cedres",
            "@type": ["Camping"],
            "rdfs:label": { "@value": "Camping de Secours", "@language": "fr" },
            "hasContact": { "schema:telephone": "+33 2 54 11 22 33" },
            "isLocatedAt": { "schema:geo": { "schema:latitude": 47.5200, "schema:longitude": 1.2500 } }
          }]
        }"#;
        let server = spawn_mock_server(
            gzip_bytes(dt_json.as_bytes()),
            String::new(),
            true,
            String::new(),
        );
        let tmp = tempfile::tempdir().unwrap();
        let dt = sync_datatourisme_from_url(
            &format!("{}/datatourisme/lieux.json.gz", server.base_url),
            &tmp.path().join("dt.json"),
            |_| {},
        )
        .unwrap();
        let ov_url = format!("{}/overpass", server.base_url);
        let ban_url = format!("{}/ban/reverse/csv/", server.base_url);

        let fr_track = parse_gpx(LOIRE_GPX, "loire").unwrap();
        let fallback = query_track_campsites_with_endpoints(
            SourceEndpoints {
                overpass: &[ov_url.as_str()],
                reverse: &[ban_url.as_str()],
            },
            &fr_track,
            RadiusKm::default(),
            true,
            &dt.campsites,
            &tmp.path().join("ov-fr"),
            false,
        )
        .unwrap();
        assert!(fallback.warning.is_some());
        assert_eq!(fallback.matches.len(), 1);
        assert_eq!(fallback.matches[0].campsite.name, "Camping de Secours");

        let ch_gpx = r#"<gpx version="1.1"><trk><name>Swiss</name><trkseg>
            <trkpt lat="46.5197" lon="10.0000"/>
            <trkpt lat="46.5197" lon="10.1000"/>
        </trkseg></trk></gpx>"#;
        let ch_track = parse_gpx(ch_gpx, "swiss").unwrap();
        let err = query_track_campsites_with_endpoints(
            SourceEndpoints {
                overpass: &[ov_url.as_str()],
                reverse: &[ban_url.as_str()],
            },
            &ch_track,
            RadiusKm::default(),
            true,
            &dt.campsites,
            &tmp.path().join("ov-ch"),
            false,
        );
        assert!(err.is_err());
    }
}
