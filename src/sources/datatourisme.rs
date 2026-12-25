use crate::{
    campsite::{
        Campsite, DataSource, GeoPoint, MonthDay, OpeningPeriod, deduplicate_and_merge,
        format_opening_periods, is_campervan_only_name, is_excluded_by_text, normalize_phone,
        normalize_website,
    },
    config::write_atomically,
};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufReader, Read},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const DATATOURISME_URL: &str = "http://data.cquest.org/datatourisme/lieux.json.gz";
const USER_AGENT: &str = concat!("camping-gpui/", env!("CARGO_PKG_VERSION"));
const STALE_AFTER_SECS: i64 = 7 * 24 * 3600;
const CACHE_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DataTourismeCache {
    #[serde(default)]
    pub version: u32,
    pub synced_unix: i64,
    pub campsites: Vec<Campsite>,
}

impl DataTourismeCache {
    pub fn load(path: &Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn is_stale(&self) -> bool {
        self.version < CACHE_VERSION
            || unix_now().saturating_sub(self.synced_unix) >= STALE_AFTER_SECS
    }

    pub fn age_label(&self) -> String {
        let secs = unix_now().saturating_sub(self.synced_unix).max(0);
        if secs < 3600 {
            "just now".into()
        } else if secs < 86_400 {
            format!("{}h ago", secs / 3600)
        } else {
            format!("{}d ago", secs / 86_400)
        }
    }
}

#[derive(Clone, Debug)]
pub struct SyncProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub campsites_found: usize,
}

struct CountingReader<R> {
    inner: R,
    counter: Arc<AtomicU64>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.counter.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

pub fn sync_datatourisme(
    dest_path: &Path,
    on_progress: impl FnMut(SyncProgress),
) -> Result<DataTourismeCache, String> {
    sync_datatourisme_from_url(DATATOURISME_URL, dest_path, on_progress)
}

pub(crate) fn sync_datatourisme_from_url(
    url: &str,
    dest_path: &Path,
    mut on_progress: impl FnMut(SyncProgress),
) -> Result<DataTourismeCache, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(USER_AGENT)
        .build()
        .new_agent();

    let response = agent
        .get(url)
        .call()
        .map_err(|err| format!("DATAtourisme download failed: {err}"))?;

    let total_bytes = response
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let downloaded = Arc::new(AtomicU64::new(0));
    let reader = CountingReader {
        inner: response.into_body().into_reader(),
        counter: downloaded.clone(),
    };
    let decoder = GzDecoder::new(reader);

    let campsites = parse_graph_stream(decoder, |found| {
        on_progress(SyncProgress {
            downloaded_bytes: downloaded.load(Ordering::Relaxed),
            total_bytes,
            campsites_found: found,
        });
    })?;

    let deduped = deduplicate_and_merge(campsites);
    let cache = DataTourismeCache {
        version: CACHE_VERSION,
        synced_unix: unix_now(),
        campsites: deduped,
    };

    let bytes =
        serde_json::to_vec(&cache).map_err(|err| format!("Failed to encode cache: {err}"))?;
    let dir = dest_path.parent().unwrap_or(Path::new("."));
    let name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("datatourisme.json");
    write_atomically(dir, name, &bytes).map_err(|err| format!("Failed to save cache: {err}"))?;

    on_progress(SyncProgress {
        downloaded_bytes: downloaded.load(Ordering::Relaxed),
        total_bytes,
        campsites_found: cache.campsites.len(),
    });

    Ok(cache)
}

pub fn parse_graph_stream<R: Read>(
    reader: R,
    mut on_found: impl FnMut(usize),
) -> Result<Vec<Campsite>, String> {
    let mut reader = BufReader::with_capacity(128 * 1024, reader);
    let mut buf = [0u8; 64 * 1024];

    let mut header_window = Vec::new();
    let mut leftover: Vec<u8> = Vec::new();
    let mut found_graph = false;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| format!("Failed reading DATAtourisme stream: {err}"))?;
        if n == 0 {
            return Err("Unexpected EOF before @graph array in DATAtourisme feed".into());
        }
        if !found_graph {
            header_window.extend_from_slice(&buf[..n]);
            if let Some(pos) = find_bytes(&header_window, b"\"@graph\"") {
                found_graph = true;
                let after = pos + b"\"@graph\"".len();
                if let Some(bracket) = header_window[after..].iter().position(|&b| b == b'[') {
                    leftover.extend_from_slice(&header_window[after + bracket + 1..]);
                    break;
                }
            } else if header_window.len() > 64 {
                let keep = header_window.len() - 16;
                header_window.drain(..keep);
            }
        } else if let Some(bracket) = buf[..n].iter().position(|&b| b == b'[') {
            leftover.extend_from_slice(&buf[bracket + 1..n]);
            break;
        }
    }

    let mut campsites = Vec::new();
    let mut obj_buf: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut depth: u32 = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut last_report = Instant::now();

    let mut process_slice = |slice: &[u8], campsites: &mut Vec<Campsite>| -> bool {
        let len = slice.len();
        let mut i = 0usize;
        let mut span_start: Option<usize> = (depth > 0).then_some(0);

        while i < len {
            if depth == 0 {
                let mut found = false;
                while i < len {
                    let b = slice[i];
                    if b == b'{' {
                        obj_buf.clear();
                        depth = 1;
                        in_string = false;
                        escaped = false;
                        span_start = Some(i);
                        i += 1;
                        found = true;
                        break;
                    } else if b == b']' {
                        return true;
                    }
                    i += 1;
                }
                if !found {
                    break;
                }
            }

            if in_string {
                if escaped {
                    escaped = false;
                    i += 1;
                }
                while let Some(rel) = slice[i..].iter().position(|&b| b == b'"' || b == b'\\') {
                    i += rel;
                    let b = slice[i];
                    i += 1;
                    if b == b'"' {
                        in_string = false;
                        break;
                    }
                    if i < len {
                        i += 1;
                    } else {
                        escaped = true;
                    }
                }
                if in_string {
                    i = len;
                }
                continue;
            }

            while let Some(rel) = slice[i..]
                .iter()
                .position(|&b| b == b'"' || b == b'{' || b == b'}')
            {
                i += rel;
                let b = slice[i];
                i += 1;
                match b {
                    b'"' => {
                        in_string = true;
                        break;
                    }
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            let start = span_start.take().unwrap_or(0);
                            let obj_bytes: &[u8] = if obj_buf.is_empty() {
                                &slice[start..i]
                            } else {
                                obj_buf.extend_from_slice(&slice[start..i]);
                                &obj_buf
                            };
                            if contains_camping_hint(obj_bytes)
                                && let Ok(val) = serde_json::from_slice::<Value>(obj_bytes)
                                && let Some(camp) = parse_datatourisme_object(&val)
                            {
                                campsites.push(camp);
                            }
                            obj_buf.clear();
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if !in_string && depth > 0 {
                i = len;
            }
        }

        if depth > 0
            && let Some(start) = span_start
        {
            obj_buf.extend_from_slice(&slice[start..len]);
        }
        false
    };

    if !leftover.is_empty() && process_slice(&leftover, &mut campsites) {
        return Ok(campsites);
    }

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| format!("Failed reading DATAtourisme stream: {err}"))?;
        if n == 0 {
            break;
        }
        let done = process_slice(&buf[..n], &mut campsites);
        if last_report.elapsed() >= Duration::from_millis(250) {
            on_found(campsites.len());
            last_report = Instant::now();
        }
        if done {
            break;
        }
    }

    on_found(campsites.len());
    Ok(campsites)
}

fn contains_camping_hint(bytes: &[u8]) -> bool {
    find_bytes(bytes, b"Camping").is_some() || find_bytes(bytes, b"NaturalArea").is_some()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    if needle.len() > haystack.len() {
        return None;
    }
    let last = haystack.len() - needle.len();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..=last].iter().position(|&b| b == first) {
        let idx = pos + rel;
        if haystack[idx + 1..idx + needle.len()] == *rest {
            return Some(idx);
        }
        pos = idx + 1;
    }
    None
}

fn jsonld_nodes(val: &Value) -> &[Value] {
    match val {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(_) => std::slice::from_ref(val),
        _ => &[],
    }
}

fn parse_datatourisme_object(obj: &Value) -> Option<Campsite> {
    let types = collect_type_names(obj.get("@type")?);

    let is_camping = types
        .iter()
        .any(|t| t == "Camping" || t == "CampingAndCaravanning" || t == "NaturalArea");
    if !is_camping {
        return None;
    }

    let excluded_types = [
        "YouthHostel",
        "YouthHostelAndInternationalCenter",
        "CollectiveAccommodation",
        "GroupLodging",
        "Guesthouse",
        "BedAndBreakfast",
        "SelfCateringAccommodation",
        "StopOverLodging",
        "MountainRefuge",
        "Refuge",
        "HolidayResort",
        "ClubOrHolidayVillage",
        "ResidentialLeisurePark",
        "Hotel",
        "HotelTrade",
        "FurnishedAccommodation",
        "Naturism",
    ];
    if types.iter().any(|t| excluded_types.contains(&t.as_str())) {
        return None;
    }

    let has_campervan_type = types.iter().any(|t| t == "CamperVanArea");
    let has_explicit_camping = types.iter().any(|t| t == "Camping" || t == "NaturalArea");
    if has_campervan_type && !has_explicit_camping {
        return None;
    }

    let id = obj
        .get("@id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let name = extract_localized_text(obj.get("rdfs:label"))?;
    let comment = extract_localized_text(obj.get("rdfs:comment")).unwrap_or_default();

    if is_excluded_by_text(&name, &comment) {
        return None;
    }

    if let Some(themes) = obj.get("hasTheme")
        && value_mentions_naturist(themes)
    {
        return None;
    }

    let loc = extract_location(obj.get("isLocatedAt")?)?;
    let (phone, email, website) = extract_contact(obj.get("hasContact"));
    let stars = extract_stars(obj.get("hasReview"));
    let opening_periods = extract_opening_periods(
        obj.get("isLocatedAt"),
        obj.get("schema:openingHoursSpecification"),
    );
    let opening_hours = format_opening_periods(&opening_periods);

    let municipal = name.to_lowercase().contains("municipal");
    let campervan_only = is_campervan_only_name(&name, None);

    Some(Campsite {
        id: format!("dt:{id}"),
        name,
        lat: loc.lat,
        lon: loc.lon,
        phone,
        email,
        website,
        address: loc.address,
        postcode: loc.postcode,
        city: loc.city,
        stars,
        municipal,
        tents: None,
        campervan_only,
        opening_hours,
        opening_periods,
        source: DataSource::DataTourisme,
        osm_url: None,
    })
}

fn collect_type_names(val: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match val {
        Value::String(s) => out.push(short_type_name(s)),
        Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(short_type_name(s));
                }
            }
        }
        _ => {}
    }
    out
}

fn short_type_name(raw: &str) -> String {
    raw.rsplit(['#', '/', ':']).next().unwrap_or(raw).to_owned()
}

fn extract_localized_text(val: Option<&Value>) -> Option<String> {
    let val = val?;
    match val {
        Value::String(s) => clean_opt(s),
        Value::Object(map) => map
            .get("@value")
            .and_then(Value::as_str)
            .and_then(clean_opt),
        Value::Array(arr) => {
            for item in arr {
                if item.get("@language").and_then(Value::as_str) == Some("fr")
                    && let Some(s) = extract_localized_text(Some(item))
                {
                    return Some(s);
                }
            }
            arr.iter()
                .find_map(|item| extract_localized_text(Some(item)))
        }
        _ => None,
    }
}

fn value_mentions_naturist(val: &Value) -> bool {
    match val {
        Value::String(s) => {
            let l = s.to_lowercase();
            l.contains("naturis") || l.contains("nudis")
        }
        Value::Array(arr) => arr.iter().any(value_mentions_naturist),
        Value::Object(map) => map.values().any(value_mentions_naturist),
        _ => false,
    }
}

struct ParsedLocation {
    lat: f64,
    lon: f64,
    address: Option<String>,
    postcode: Option<String>,
    city: Option<String>,
}

fn extract_location(val: &Value) -> Option<ParsedLocation> {
    let loc = jsonld_nodes(val).first()?;
    let geo = jsonld_nodes(loc.get("schema:geo")?).first()?;
    let coords = GeoPoint::new(
        parse_jsonld_f64(geo.get("schema:latitude")?)?,
        parse_jsonld_f64(geo.get("schema:longitude")?)?,
    )?;

    let addr = loc
        .get("schema:address")
        .and_then(|a| jsonld_nodes(a).first());
    let street = addr
        .and_then(|a| a.get("schema:streetAddress"))
        .map(collect_strings_vec)
        .filter(|parts| !parts.is_empty())
        .map(|parts| parts.join(", "));
    let postcode = addr
        .and_then(|a| a.get("schema:postalCode"))
        .and_then(first_string);
    let city = addr
        .and_then(|a| a.get("schema:addressLocality"))
        .and_then(first_string)
        .or_else(|| {
            addr.and_then(|a| a.get("hasAddressCity"))
                .and_then(|c| c.get("rdfs:label"))
                .and_then(|lbl| extract_localized_text(Some(lbl)))
        });

    Some(ParsedLocation {
        lat: coords.lat,
        lon: coords.lon,
        address: street,
        postcode,
        city,
    })
}

fn parse_jsonld_f64(val: &Value) -> Option<f64> {
    match val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok(),
        Value::Object(map) => map.get("@value").and_then(parse_jsonld_f64),
        _ => None,
    }
}

fn extract_contact(val: Option<&Value>) -> (Option<String>, Option<String>, Option<String>) {
    let Some(val) = val else {
        return (None, None, None);
    };
    let mut phones = Vec::new();
    let mut email = None;
    let mut website = None;

    for node in jsonld_nodes(val) {
        if let Some(tel) = node.get("schema:telephone") {
            collect_strings(tel, &mut phones);
        }
        if email.is_none()
            && let Some(em) = node.get("schema:email")
        {
            email = collect_strings_vec(em)
                .into_iter()
                .find(|s| s.contains('@'));
        }
        if website.is_none()
            && let Some(hp) = node.get("foaf:homepage")
        {
            website = collect_strings_vec(hp)
                .into_iter()
                .find_map(|s| normalize_website(&s));
        }
    }

    let phone = (!phones.is_empty())
        .then(|| phones.join(";"))
        .and_then(|joined| normalize_phone(&joined));

    (phone, email, website)
}

fn collect_strings_vec(val: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_strings(val, &mut out);
    out
}

fn first_string(val: &Value) -> Option<String> {
    collect_strings_vec(val).into_iter().next()
}

fn collect_strings(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => {
            if let Some(clean) = clean_opt(s) {
                out.push(clean);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_strings(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(v) = map.get("@value") {
                collect_strings(v, out);
            }
        }
        _ => {}
    }
}

fn extract_stars(val: Option<&Value>) -> Option<u8> {
    for rev in jsonld_nodes(val?) {
        let Some(rv) = rev.get("hasReviewValue") else {
            continue;
        };
        if let Some(id) = rv.get("@id").and_then(Value::as_str)
            && let Some(rest) = id.strip_prefix("kb:ScaleRating_")
            && let Some(digit) = rest.chars().next().and_then(|c| c.to_digit(10))
            && (1..=5).contains(&digit)
        {
            return Some(digit as u8);
        }
        if let Some(rating) = rv.get("schema:ratingValue").and_then(parse_jsonld_f64) {
            let rounded = rating.round() as i64;
            if (1..=5).contains(&rounded) {
                return Some(rounded as u8);
            }
        }
    }
    None
}

fn extract_opening_periods(
    located_at: Option<&Value>,
    top_level_spec: Option<&Value>,
) -> Vec<OpeningPeriod> {
    let mut periods = Vec::new();
    let mut collect_from_spec = |spec: &Value| {
        for item in jsonld_nodes(spec) {
            if let (Some(from), Some(through)) = (
                item.get("schema:validFrom").and_then(parse_iso_month_day),
                item.get("schema:validThrough")
                    .and_then(parse_iso_month_day),
            ) {
                let period = OpeningPeriod::from_month_days(from, through);
                if !periods.contains(&period) {
                    periods.push(period);
                }
            }
        }
    };

    if let Some(loc) = located_at {
        for node in jsonld_nodes(loc) {
            if let Some(spec) = node.get("schema:openingHoursSpecification") {
                collect_from_spec(spec);
            }
        }
    }
    if let Some(spec) = top_level_spec {
        collect_from_spec(spec);
    }

    periods.sort();
    periods
}

fn parse_iso_month_day(val: &Value) -> Option<MonthDay> {
    let s = match val {
        Value::String(s) => s.as_str(),
        Value::Object(map) => map.get("@value")?.as_str()?,
        _ => return None,
    };
    let mut parts = s.trim().split('T').next()?.split('-');
    let _year = parts.next()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    MonthDay::new(month, day)
}

fn clean_opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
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

    #[test]
    fn streams_graph_extracts_phones_and_filters_non_campsites() {
        let fixture = r#"{
          "@context": { "@vocab": "https://www.datatourisme.fr/ontology/core#" },
          "@graph": [
            {
              "@id": "https://data.datatourisme.fr/1/camp-ok",
              "@type": ["Accommodation", "Camping", "CampingAndCaravanning"],
              "rdfs:label": { "@value": "Camping Municipal de la Loire", "@language": "fr" },
              "hasContact": {
                "schema:telephone": ["+33 2 54 20 46 96"],
                "schema:email": "info@loire-camp.fr",
                "foaf:homepage": "https://loire-camp.fr"
              },
              "isLocatedAt": {
                "schema:geo": {
                  "schema:latitude": { "@value": "47.5179", "@type": "xsd:float" },
                  "schema:longitude": { "@value": "1.2481", "@type": "xsd:float" }
                },
                "schema:address": {
                  "schema:streetAddress": ["12 Rue du Fleuve"],
                  "schema:postalCode": "41150",
                  "schema:addressLocality": "Chaumont-sur-Loire"
                },
                "schema:openingHoursSpecification": {
                  "schema:validFrom": { "@value": "2027-04-30T00:00:00+02:00", "@type": "xsd:dateTime" },
                  "schema:validThrough": { "@value": "2027-10-03T23:59:59+02:00", "@type": "xsd:dateTime" }
                }
              },
              "hasReview": {
                "hasReviewValue": { "@id": "kb:ScaleRating_3etoiles" }
              }
            },
            {
              "@id": "https://data.datatourisme.fr/1/natural-area",
              "@type": ["Accommodation", "https://www.datatourisme.fr/ontology/core#NaturalArea"],
              "rdfs:label": { "@value": "Aire Naturelle de la Plage", "@language": "fr" },
              "hasContact": { "schema:telephone": "+33 2 47 00 11 22" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 47.41, "schema:longitude": 0.99 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/campervan-only",
              "@type": ["Accommodation", "CamperVanArea", "CampingAndCaravanning"],
              "rdfs:label": { "@value": "Aire camping-car de Madine", "@language": "fr" },
              "hasContact": { "schema:telephone": "+33 3 29 89 32 50" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 48.9, "schema:longitude": 5.7 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/naturist",
              "@type": ["Accommodation", "Camping", "CampingAndCaravanning"],
              "rdfs:label": { "@value": "Camping Naturiste Le Soleil", "@language": "fr" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 44.0, "schema:longitude": 4.0 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/hostel",
              "@type": ["Accommodation", "YouthHostel", "CampingAndCaravanning"],
              "rdfs:label": { "@value": "Auberge de Jeunesse", "@language": "fr" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 48.0, "schema:longitude": 2.0 } }
            },
            {
              "@id": "https://data.datatourisme.fr/1/gite",
              "@type": ["Accommodation", "GroupLodging"],
              "rdfs:label": { "@value": "Gîte de Groupe", "@language": "fr" },
              "isLocatedAt": { "schema:geo": { "schema:latitude": 47.0, "schema:longitude": 1.0 } }
            }
          ]
        }"#;

        let sites = parse_graph_stream(fixture.as_bytes(), |_| {}).unwrap();
        assert_eq!(sites.len(), 2);
        let c = &sites[0];
        assert_eq!(c.name, "Camping Municipal de la Loire");
        assert_eq!(c.phone.as_deref(), Some("+33 2 54 20 46 96"));
        assert_eq!(c.email.as_deref(), Some("info@loire-camp.fr"));
        assert_eq!(c.website.as_deref(), Some("https://loire-camp.fr"));
        assert_eq!(c.city.as_deref(), Some("Chaumont-sur-Loire"));
        assert_eq!(c.postcode.as_deref(), Some("41150"));
        assert_eq!(c.stars, Some(3));
        assert!(c.municipal);
        assert_eq!(c.opening_periods.len(), 1);
        assert_eq!(
            c.opening_periods[0],
            OpeningPeriod::new(4, 30, 10, 3).unwrap()
        );
        assert_eq!(c.opening_hours.as_deref(), Some("30 Apr – 03 Oct"));

        assert_eq!(sites[1].name, "Aire Naturelle de la Plage");
        assert_eq!(sites[1].phone.as_deref(), Some("+33 2 47 00 11 22"));
    }
}
