use crate::{
    campsite::{
        Campsite, DataSource, GeoPoint, OpeningPeriod, is_campervan_only_name, is_excluded_by_text,
        normalize_phone, normalize_website, parse_osm_opening_periods,
    },
    checked::RadiusKm,
    config::write_atomically,
    gpx::GpxTrack,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const OVERPASS_ENDPOINTS: [&str; 2] = [
    "https://overpass-api.de/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
];
const USER_AGENT: &str = concat!("camping-gpui/", env!("CARGO_PKG_VERSION"));
const CACHE_TTL_SECS: i64 = 7 * 24 * 3600;
const SIMPLIFY_TOLERANCE_KM: f64 = 0.4;
const MAX_POINTS_PER_CHUNK: usize = 120;
const OVERPASS_RADIUS_PAD_M: u32 = 500;
const CACHE_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct CachedOverpass {
    #[serde(default)]
    version: u32,
    fetched_unix: i64,
    campsites: Vec<Campsite>,
}

pub struct OverpassResult {
    pub campsites: Vec<Campsite>,
    pub from_cache: bool,
}

pub fn fetch_corridor(
    track: &GpxTrack,
    radius: RadiusKm,
    cache_dir: &Path,
    force_refresh: bool,
) -> Result<OverpassResult, String> {
    let cache_name = format!("{}_{}.json", track.fingerprint, radius.meters());
    let cache_path = cache_dir.join(&cache_name);
    let now = unix_now();

    if !force_refresh
        && let Ok(raw) = fs::read_to_string(&cache_path)
        && let Ok(cached) = serde_json::from_str::<CachedOverpass>(&raw)
        && cached.version >= CACHE_VERSION
        && now.saturating_sub(cached.fetched_unix) < CACHE_TTL_SECS
    {
        return Ok(OverpassResult {
            campsites: cached.campsites,
            from_cache: true,
        });
    }

    let chunks = track.simplified_chunks(SIMPLIFY_TOLERANCE_KM, MAX_POINTS_PER_CHUNK);
    let query_radius_m = radius.meters().saturating_add(OVERPASS_RADIUS_PAD_M);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(35)))
        .user_agent(USER_AGENT)
        .build()
        .new_agent();

    let mut all = Vec::new();
    for chunk in chunks {
        let query = build_query(&chunk, query_radius_m);
        let body = execute_overpass(&agent, &query)?;
        let parsed = parse_overpass_json(&body)?;
        all.extend(parsed);
    }

    let payload = CachedOverpass {
        version: CACHE_VERSION,
        fetched_unix: now,
        campsites: all.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = write_atomically(cache_dir, &cache_name, &bytes);
    }

    Ok(OverpassResult {
        campsites: all,
        from_cache: false,
    })
}

fn build_query(coords: &[(f64, f64)], radius_m: u32) -> String {
    let mut list = String::with_capacity(coords.len() * 20);
    for (idx, (lat, lon)) in coords.iter().enumerate() {
        if idx > 0 {
            list.push(',');
        }
        use std::fmt::Write;
        let _ = write!(list, "{lat:.5},{lon:.5}");
    }
    format!(
        "[out:json][timeout:30];(nwr[\"tourism\"=\"camp_site\"](around:{radius_m},{list}););out center tags;"
    )
}

fn execute_overpass(agent: &ureq::Agent, query: &str) -> Result<String, String> {
    let mut last_err = String::new();
    for endpoint in OVERPASS_ENDPOINTS {
        let resp = agent
            .post(endpoint)
            .header("Accept", "application/json")
            .send_form([("data", query)]);
        match resp {
            Ok(mut response) => match response.body_mut().read_to_string() {
                Ok(text) => return Ok(text),
                Err(err) => last_err = format!("{endpoint}: {err}"),
            },
            Err(err) => last_err = format!("{endpoint}: {err}"),
        }
    }
    Err(format!("Overpass query failed: {last_err}"))
}

#[derive(Deserialize)]
struct OverpassResponse {
    #[serde(default)]
    elements: Vec<OverpassElement>,
}

#[derive(Deserialize)]
struct OverpassElement {
    #[serde(rename = "type")]
    kind: String,
    id: u64,
    lat: Option<f64>,
    lon: Option<f64>,
    center: Option<OverpassCenter>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct OverpassCenter {
    lat: f64,
    lon: f64,
}

pub fn parse_overpass_json(json: &str) -> Result<Vec<Campsite>, String> {
    let parsed: OverpassResponse =
        serde_json::from_str(json).map_err(|err| format!("Invalid Overpass JSON: {err}"))?;
    let mut out = Vec::with_capacity(parsed.elements.len());
    for el in parsed.elements {
        if let Some(camp) = element_to_campsite(el) {
            out.push(camp);
        }
    }
    Ok(out)
}

fn element_to_campsite(el: OverpassElement) -> Option<Campsite> {
    let coords = match (el.lat, el.lon, el.center) {
        (Some(lat), Some(lon), _) => GeoPoint::new(lat, lon)?,
        (_, _, Some(c)) => GeoPoint::new(c.lat, c.lon)?,
        _ => return None,
    };
    let (lat, lon) = (coords.lat, coords.lon);

    let tags = &el.tags;
    let get = |k: &str| {
        tags.get(k)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };

    // Strict exclusions on OSM tags: naturist camps, youth hostels, backcountry bivouac-only, gîtes
    if is_excluded_osm_tags(tags) {
        return None;
    }

    let name = get("name")
        .or_else(|| get("official_name"))
        .or_else(|| get("alt_name"))
        .unwrap_or("Unnamed campsite")
        .to_owned();
    let description = get("description").unwrap_or("");
    if is_excluded_by_text(&name, description) {
        return None;
    }

    let tents = match get("tents").map(str::to_lowercase).as_deref() {
        Some("yes" | "designated" | "only") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };

    let campervan_only = is_campervan_only_osm(tags, &name, tents);

    let phone = get("phone")
        .or_else(|| get("contact:phone"))
        .or_else(|| get("telephone"))
        .or_else(|| get("contact:mobile"))
        .and_then(normalize_phone);
    let email = get("email")
        .or_else(|| get("contact:email"))
        .map(str::to_owned);
    let website = get("website")
        .or_else(|| get("contact:website"))
        .or_else(|| get("url"))
        .and_then(normalize_website);

    let housenumber = get("addr:housenumber").or_else(|| get("contact:housenumber"));
    let street_name = get("addr:street")
        .or_else(|| get("contact:street"))
        .or_else(|| get("addr:place"))
        .or_else(|| get("addr:hamlet"));
    let street = match (housenumber, street_name) {
        (Some(n), Some(s)) => Some(format!("{n} {s}")),
        (None, Some(s)) => Some(s.to_owned()),
        _ => get("addr:full").map(str::to_owned),
    };
    let postcode = get("addr:postcode")
        .or_else(|| get("contact:postcode"))
        .map(str::to_owned);
    let city = get("addr:city")
        .or_else(|| get("contact:city"))
        .or_else(|| get("addr:town"))
        .or_else(|| get("addr:municipality"))
        .or_else(|| get("addr:village"))
        .map(str::to_owned);

    let stars = get("stars").and_then(|s| {
        s.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u8>()
            .ok()
            .filter(|&n| (1..=5).contains(&n))
    });

    let operator_lower = get("operator").unwrap_or("").to_lowercase();
    let name_lower = name.to_lowercase();
    let municipal = name_lower.contains("municipal")
        || operator_lower.contains("commune")
        || operator_lower.contains("mairie")
        || operator_lower.contains("ville de");

    let opening_hours = get("opening_hours").map(str::to_owned);
    let mut opening_periods = opening_hours
        .as_deref()
        .map(parse_osm_opening_periods)
        .unwrap_or_default();
    if opening_periods.is_empty() && get("seasonal").is_some_and(|s| s.eq_ignore_ascii_case("no")) {
        opening_periods.push(OpeningPeriod::year_round());
    }
    let osm_url = Some(format!(
        "https://www.openstreetmap.org/{}/{}",
        el.kind, el.id
    ));

    Some(Campsite {
        id: format!("osm:{}:{}", el.kind, el.id),
        name,
        lat,
        lon,
        phone,
        email,
        website,
        address: street,
        postcode,
        city,
        stars,
        municipal,
        tents,
        campervan_only,
        opening_hours,
        opening_periods,
        source: DataSource::Osm,
        osm_url,
    })
}

fn is_excluded_osm_tags(tags: &HashMap<String, String>) -> bool {
    let val = |k: &str| tags.get(k).map(|s| s.trim().to_lowercase());

    // Naturist / nudist exclusion
    if matches!(
        val("nudism").as_deref(),
        Some("yes" | "obligatory" | "designated" | "permissive" | "customary")
    ) || matches!(val("naturism").as_deref(), Some("yes" | "obligatory"))
        || matches!(val("camp_site:naturist").as_deref(), Some("yes"))
        || matches!(val("clothing").as_deref(), Some("no" | "optional"))
    {
        return true;
    }

    // Youth hostel / gîte / private / scout-only exclusions
    if matches!(
        val("tourism").as_deref(),
        Some("hostel" | "guest_house" | "chalet" | "alpine_hut" | "wilderness_hut" | "hotel")
    ) {
        return true;
    }
    if matches!(val("group_only").as_deref(), Some("yes"))
        || matches!(val("scout").as_deref(), Some("yes"))
    {
        return true;
    }

    false
}

fn is_campervan_only_osm(tags: &HashMap<String, String>, name: &str, tents: Option<bool>) -> bool {
    let val = |k: &str| tags.get(k).map(|s| s.trim().to_lowercase());
    if tents == Some(false) {
        return true;
    }
    if matches!(val("motorhome").as_deref(), Some("only"))
        || matches!(val("caravans").as_deref(), Some("only"))
        || matches!(val("camp_site").as_deref(), Some("static_caravans"))
    {
        return true;
    }
    is_campervan_only_name(name, tents)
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
    fn parses_overpass_and_filters_excluded_sites() {
        let json = r#"{
            "elements": [
                {
                    "type": "way",
                    "id": 101,
                    "center": { "lat": 47.5179, "lon": 1.2481 },
                    "tags": {
                        "tourism": "camp_site",
                        "name": "Camping des Cèdres",
                        "phone": "+33 2 54 20 46 96",
                        "stars": "2",
                        "tents": "yes",
                        "addr:city": "Chaumont-sur-Loire"
                    }
                },
                {
                    "type": "node",
                    "id": 102,
                    "lat": 47.52,
                    "lon": 1.25,
                    "tags": {
                        "tourism": "camp_site",
                        "name": "Domaine Naturiste du Val",
                        "nudism": "yes",
                        "phone": "+33 2 54 00 00 01"
                    }
                },
                {
                    "type": "node",
                    "id": 103,
                    "lat": 47.53,
                    "lon": 1.26,
                    "tags": {
                        "tourism": "camp_site",
                        "name": "Auberge de Jeunesse de Blois"
                    }
                },
                {
                    "type": "node",
                    "id": 104,
                    "lat": 47.54,
                    "lon": 1.27,
                    "tags": {
                        "tourism": "camp_site",
                        "name": "Aire camping-car de Saint Avertin",
                        "phone": "+33 2 47 27 87 47"
                    }
                }
            ]
        }"#;

        let sites = parse_overpass_json(json).unwrap();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].name, "Camping des Cèdres");
        assert_eq!(sites[0].phone.as_deref(), Some("+33 2 54 20 46 96"));
        assert_eq!(sites[0].stars, Some(2));
        assert!(!sites[0].campervan_only);
        assert_eq!(sites[1].name, "Aire camping-car de Saint Avertin");
        assert!(sites[1].campervan_only);
    }
}
