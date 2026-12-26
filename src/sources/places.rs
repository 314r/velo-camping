use crate::{
    campsite::GeoPoint,
    config::write_atomically,
    gpx::{GpxTrack, haversine_km},
    roadbook::{NamedPlace, PlaceKind},
    sources::{geocode, overpass},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const USER_AGENT: &str = concat!("camping-gpui/", env!("CARGO_PKG_VERSION"));
const CACHE_TTL_SECS: i64 = 7 * 24 * 3600;
const CACHE_VERSION: u32 = 1;
const SIMPLIFY_TOLERANCE_KM: f64 = 0.5;
const MAX_POINTS_PER_CHUNK: usize = 120;
const PLACES_RADIUS_M: u32 = 3000;
const MAX_BAN_SAMPLES: usize = 64;

#[derive(Clone, Debug)]
pub struct PlacesOutcome {
    pub places: Vec<NamedPlace>,
    pub warning: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CachedPlaces {
    #[serde(default)]
    version: u32,
    fetched_unix: i64,
    places: Vec<NamedPlace>,
}

pub fn fetch_track_places(
    track: &GpxTrack,
    cache_dir: &Path,
    force_refresh: bool,
) -> Result<PlacesOutcome, String> {
    fetch_track_places_with_endpoints(
        &overpass::OVERPASS_ENDPOINTS,
        &geocode::REVERSE_ENDPOINTS,
        track,
        cache_dir,
        force_refresh,
    )
}

pub(crate) fn fetch_track_places_with_endpoints(
    overpass_endpoints: &[&str],
    reverse_endpoints: &[&str],
    track: &GpxTrack,
    cache_dir: &Path,
    force_refresh: bool,
) -> Result<PlacesOutcome, String> {
    let cache_name = format!("{}.json", track.fingerprint);
    let cache_path = cache_dir.join(&cache_name);
    let now = unix_now();

    if !force_refresh
        && let Ok(raw) = fs::read_to_string(&cache_path)
        && let Ok(cached) = serde_json::from_str::<CachedPlaces>(&raw)
        && cached.version >= CACHE_VERSION
        && now.saturating_sub(cached.fetched_unix) < CACHE_TTL_SECS
    {
        return Ok(PlacesOutcome {
            places: cached.places,
            warning: None,
        });
    }

    let chunks = track.simplified_chunks(SIMPLIFY_TOLERANCE_KM, MAX_POINTS_PER_CHUNK);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(35)))
        .user_agent(USER_AGENT)
        .build()
        .new_agent();

    let mut overpass_places = Vec::new();
    let mut overpass_err = None;

    for chunk in chunks {
        let query = build_places_query(&chunk, PLACES_RADIUS_M);
        match overpass::execute_overpass(overpass_endpoints, &agent, &query)
            .and_then(|body| parse_overpass_places_json(&body))
        {
            Ok(parsed) => overpass_places.extend(parsed),
            Err(err) => {
                overpass_err = Some(err);
                break;
            }
        }
    }

    let mut places = if overpass_err.is_none() {
        deduplicate_raw_places(overpass_places)
    } else {
        Vec::new()
    };

    if track.bbox.overlaps_france() {
        let samples = missing_coverage_samples(track, &places);
        if !samples.is_empty() {
            let reversed =
                geocode::reverse_geocode_places_from_endpoints(reverse_endpoints, &samples);
            for rp in reversed {
                places.push(NamedPlace {
                    name: rp.name,
                    kind: if rp.is_locality {
                        PlaceKind::Locality
                    } else {
                        PlaceKind::Village
                    },
                    lat: rp.lat,
                    lon: rp.lon,
                });
            }
            places = deduplicate_raw_places(places);
        }
    }

    if let Some(err) = overpass_err {
        if !places.is_empty() {
            return Ok(PlacesOutcome {
                places,
                warning: Some(format!(
                    "OpenStreetMap places unavailable ({err}); using French BAN communes."
                )),
            });
        }
        return Err(err);
    }

    let payload = CachedPlaces {
        version: CACHE_VERSION,
        fetched_unix: now,
        places: places.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = write_atomically(cache_dir, &cache_name, &bytes);
    }

    Ok(PlacesOutcome {
        places,
        warning: None,
    })
}

fn build_places_query(coords: &[(f64, f64)], radius_m: u32) -> String {
    let mut list = String::with_capacity(coords.len() * 20);
    for (idx, (lat, lon)) in coords.iter().enumerate() {
        if idx > 0 {
            list.push(',');
        }
        use std::fmt::Write;
        let _ = write!(list, "{lat:.5},{lon:.5}");
    }
    format!(
        "[out:json][timeout:30];(node[\"place\"~\"^(city|town|village|suburb|borough|quarter|hamlet|locality)$\"][\"name\"](around:{radius_m},{list}););out body;"
    )
}

#[derive(Deserialize)]
struct OverpassPlacesResponse {
    #[serde(default)]
    elements: Vec<OverpassPlaceElement>,
}

#[derive(Deserialize)]
struct OverpassPlaceElement {
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

pub fn parse_overpass_places_json(json: &str) -> Result<Vec<NamedPlace>, String> {
    let parsed: OverpassPlacesResponse =
        serde_json::from_str(json).map_err(|err| format!("Invalid Overpass JSON: {err}"))?;
    let mut out = Vec::with_capacity(parsed.elements.len());
    for el in parsed.elements {
        let (Some(lat), Some(lon)) = (el.lat, el.lon) else {
            continue;
        };
        let Some(coords) = GeoPoint::new(lat, lon) else {
            continue;
        };
        let Some(kind) = el
            .tags
            .get("place")
            .and_then(|v| parse_place_kind(v.trim()))
        else {
            continue;
        };
        let Some(name) = el
            .tags
            .get("name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        out.push(NamedPlace {
            name: name.to_owned(),
            kind,
            lat: coords.lat,
            lon: coords.lon,
        });
    }
    Ok(out)
}

fn parse_place_kind(raw: &str) -> Option<PlaceKind> {
    match raw {
        "city" => Some(PlaceKind::City),
        "town" => Some(PlaceKind::Town),
        "village" => Some(PlaceKind::Village),
        "suburb" | "borough" | "quarter" => Some(PlaceKind::Suburb),
        "hamlet" => Some(PlaceKind::Hamlet),
        "locality" | "isolated_dwelling" => Some(PlaceKind::Locality),
        _ => None,
    }
}

fn deduplicate_raw_places(places: Vec<NamedPlace>) -> Vec<NamedPlace> {
    let mut kept: Vec<NamedPlace> = Vec::with_capacity(places.len());
    for place in places {
        let existing = kept.iter_mut().find(|other| {
            other.name.eq_ignore_ascii_case(&place.name)
                && haversine_km(other.lat, other.lon, place.lat, place.lon) < 0.8
        });
        if let Some(other) = existing {
            if place.kind < other.kind {
                *other = place;
            }
        } else {
            kept.push(place);
        }
    }
    kept
}

fn missing_coverage_samples(track: &GpxTrack, places: &[NamedPlace]) -> Vec<(f64, f64)> {
    let Some(first) = track.points.first() else {
        return Vec::new();
    };
    let Some(last) = track.points.last() else {
        return Vec::new();
    };

    let mut covered_kms: Vec<f64> = Vec::new();
    let mut has_start = false;
    let mut has_end = false;

    for p in places {
        if haversine_km(first.lat, first.lon, p.lat, p.lon) <= 2.0 {
            has_start = true;
        }
        if haversine_km(last.lat, last.lon, p.lat, p.lon) <= 2.0 {
            has_end = true;
        }
        for pass in track.project_all_passes(p.lat, p.lon, p.kind.max_detour_km(), 5.0) {
            covered_kms.push(pass.route_km);
        }
    }
    covered_kms.sort_by(f64::total_cmp);

    let mut sample_kms = Vec::new();
    if !has_start {
        sample_kms.push(0.0);
    }

    let mut prev = 0.0;
    for km in covered_kms
        .into_iter()
        .chain(std::iter::once(track.total_km))
    {
        if km - prev > 6.5 {
            let count = ((km - prev) / 4.5).floor() as usize;
            let step = (km - prev) / (count + 1) as f64;
            for i in 1..=count {
                sample_kms.push(prev + step * i as f64);
            }
        }
        prev = km;
    }

    if !has_end && track.total_km > 0.5 {
        sample_kms.push(track.total_km);
    }

    if sample_kms.len() > MAX_BAN_SAMPLES {
        let stride = (sample_kms.len() as f64) / (MAX_BAN_SAMPLES as f64);
        sample_kms = (0..MAX_BAN_SAMPLES)
            .map(|i| sample_kms[((i as f64) * stride).floor() as usize])
            .collect();
    }

    sample_kms
        .into_iter()
        .filter_map(|km| track.point_at_km(km))
        .collect()
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpx::parse_gpx;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        thread,
    };

    fn spawn_places_mock(
        overpass_json: String,
        overpass_fail: bool,
        ban_csv: String,
    ) -> (
        String,
        Arc<AtomicUsize>,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let ov_hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let hits = ov_hits.clone();
        let stop_flag = stop.clone();

        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end = loop {
                    let Ok(n) = stream.read(&mut tmp) else {
                        break None;
                    };
                    if n == 0 {
                        break None;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(pos + 4);
                    }
                };
                let Some(header_end) = header_end else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let content_len = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    let Ok(n) = stream.read(&mut tmp) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }

                let first_line = headers.lines().next().unwrap_or("");
                let (status, ct, body): (&str, &str, &[u8]) =
                    if first_line.starts_with("POST /overpass ") {
                        hits.fetch_add(1, Ordering::SeqCst);
                        if overpass_fail {
                            ("503 Service Unavailable", "text/plain", b"down")
                        } else {
                            ("200 OK", "application/json", overpass_json.as_bytes())
                        }
                    } else if first_line.starts_with("POST /ban ") {
                        ("200 OK", "text/csv; charset=utf-8", ban_csv.as_bytes())
                    } else {
                        ("404 Not Found", "text/plain", b"not found")
                    };

                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });

        (format!("http://{addr}"), ov_hits, stop, handle)
    }

    const TRACK_XML: &str = r#"<gpx version="1.1"><trk><name>Loire Sample</name><trkseg>
        <trkpt lat="47.5861" lon="1.3359"/>
        <trkpt lat="47.5179" lon="1.2481"/>
        <trkpt lat="47.4126" lon="0.9827"/>
    </trkseg></trk></gpx>"#;

    #[test]
    fn fetches_caches_and_refreshes_overpass_places() {
        let ov_json = r#"{
          "elements": [
            { "type": "node", "id": 1, "lat": 47.5861, "lon": 1.3359, "tags": { "place": "city", "name": "Blois" } },
            { "type": "node", "id": 2, "lat": 47.5179, "lon": 1.2481, "tags": { "place": "village", "name": "Chaumont-sur-Loire" } },
            { "type": "node", "id": 3, "lat": 47.4126, "lon": 0.9827, "tags": { "place": "town", "name": "Amboise" } }
          ]
        }"#;

        let (base, hits, stop, handle) = spawn_places_mock(ov_json.into(), false, String::new());
        let track = parse_gpx(TRACK_XML, "loire").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let ov_url = format!("{base}/overpass");
        let ban_url = format!("{base}/ban");

        let first = fetch_track_places_with_endpoints(
            &[ov_url.as_str()],
            &[ban_url.as_str()],
            &track,
            tmp.path(),
            false,
        )
        .unwrap();
        assert_eq!(first.places.len(), 3);
        assert_eq!(first.warning, None);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let second = fetch_track_places_with_endpoints(
            &[ov_url.as_str()],
            &[ban_url.as_str()],
            &track,
            tmp.path(),
            false,
        )
        .unwrap();
        assert_eq!(second.places.len(), 3);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "second read must hit disk cache"
        );

        let refreshed = fetch_track_places_with_endpoints(
            &[ov_url.as_str()],
            &[ban_url.as_str()],
            &track,
            tmp.path(),
            true,
        )
        .unwrap();
        assert_eq!(refreshed.places.len(), 3);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            2,
            "force_refresh must bypass cache"
        );

        stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(base.trim_start_matches("http://"));
        let _ = handle.join();
    }

    #[test]
    fn falls_back_to_ban_communes_in_france_when_overpass_fails() {
        let ban_csv = "\
id,lon,lat,result_longitude,result_latitude,result_distance,result_type,result_name,result_city,result_status
0,1.3359,47.5861,1.3359,47.5861,20,municipality,Blois,Blois,ok
1,1.2481,47.5179,1.2481,47.5179,15,municipality,Chaumont-sur-Loire,Chaumont-sur-Loire,ok
2,0.9827,47.4126,0.9827,47.4126,18,municipality,Amboise,Amboise,ok
";
        let (base, _hits, stop, handle) = spawn_places_mock(String::new(), true, ban_csv.into());
        let track = parse_gpx(TRACK_XML, "loire").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let ov_url = format!("{base}/overpass");
        let ban_url = format!("{base}/ban");

        let outcome = fetch_track_places_with_endpoints(
            &[ov_url.as_str()],
            &[ban_url.as_str()],
            &track,
            tmp.path(),
            false,
        )
        .unwrap();
        assert!(outcome.warning.is_some());
        assert_eq!(outcome.places.len(), 3);
        assert!(
            outcome
                .places
                .iter()
                .any(|p| p.name == "Chaumont-sur-Loire")
        );

        stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(base.trim_start_matches("http://"));
        let _ = handle.join();
    }
}
