use crate::campsite::MatchedCampsite;
use std::time::Duration;

pub(crate) const REVERSE_ENDPOINTS: [&str; 2] = [
    "https://data.geopf.fr/geocodage/reverse/csv/",
    "https://api-adresse.data.gouv.fr/reverse/csv/",
];
const USER_AGENT: &str = concat!("camping-gpui/", env!("CARGO_PKG_VERSION"));
const MAX_DISTANCE_METERS: f64 = 1500.0;

pub(crate) fn fill_missing_french_addresses_from_endpoints(
    endpoints: &[&str],
    matches: &mut [MatchedCampsite],
) {
    let missing_indices: Vec<usize> = matches
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let c = &m.campsite;
            is_in_france(c.lat, c.lon)
                && (c.address.is_none() || c.postcode.is_none() || c.city.is_none())
        })
        .map(|(i, _)| i)
        .collect();

    if missing_indices.is_empty() {
        return;
    }

    let mut csv = String::from("id,lon,lat\n");
    for &idx in &missing_indices {
        let c = &matches[idx].campsite;
        use std::fmt::Write;
        let _ = writeln!(csv, "{idx},{:.6},{:.6}", c.lon, c.lat);
    }

    let Some(response_csv) = post_batch_reverse_csv(endpoints, &csv) else {
        return;
    };

    for row in parse_reverse_csv(&response_csv) {
        let Some(m) = matches.get_mut(row.id) else {
            continue;
        };
        let c = &mut m.campsite;
        if c.address.is_none() {
            c.address = row.street_line;
        }
        if c.postcode.is_none() {
            c.postcode = row.postcode;
        }
        if c.city.is_none() {
            c.city = row.city;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReversePlace {
    pub id: usize,
    pub name: String,
    pub is_locality: bool,
    pub lat: f64,
    pub lon: f64,
}

pub(crate) fn reverse_geocode_places_from_endpoints(
    endpoints: &[&str],
    points: &[(f64, f64)],
) -> Vec<ReversePlace> {
    let french_indices: Vec<usize> = points
        .iter()
        .enumerate()
        .filter(|(_, (lat, lon))| is_in_france(*lat, *lon))
        .map(|(i, _)| i)
        .collect();
    if french_indices.is_empty() {
        return Vec::new();
    }

    let mut csv = String::from("id,lon,lat\n");
    for &idx in &french_indices {
        let (lat, lon) = points[idx];
        use std::fmt::Write;
        let _ = writeln!(csv, "{idx},{lon:.6},{lat:.6}");
    }

    let Some(response_csv) = post_batch_reverse_csv(endpoints, &csv) else {
        return Vec::new();
    };

    parse_reverse_places_csv(&response_csv, points)
}

fn parse_reverse_places_csv(csv: &str, fallback_points: &[(f64, f64)]) -> Vec<ReversePlace> {
    let mut lines = csv.lines();
    let Some(header_line) = lines.next() else {
        return Vec::new();
    };
    let headers = split_csv_line(header_line);
    let col = |name: &str| headers.iter().position(|h| h.trim() == name);

    let Some(idx_id) = col("id") else {
        return Vec::new();
    };
    let idx_status = col("result_status");
    let idx_dist = col("result_distance");
    let idx_type = col("result_type");
    let idx_name = col("result_name");
    let idx_city = col("result_city");
    let idx_lat = col("result_latitude");
    let idx_lon = col("result_longitude");

    let mut out = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        let get = |idx: Option<usize>| {
            idx.and_then(|i| cols.get(i))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };

        if let Some(status) = get(idx_status)
            && status != "ok"
        {
            continue;
        }
        if let Some(dist_str) = get(idx_dist)
            && let Ok(dist) = dist_str.parse::<f64>()
            && dist > 3500.0
        {
            continue;
        }
        let Some(id) = cols
            .get(idx_id)
            .and_then(|s| s.trim().parse::<usize>().ok())
        else {
            continue;
        };
        let Some(&(fallback_lat, fallback_lon)) = fallback_points.get(id) else {
            continue;
        };

        let result_type = get(idx_type);
        let city = get(idx_city);
        let locality = (result_type.as_deref() == Some("locality"))
            .then(|| get(idx_name))
            .flatten();

        let (name, is_locality) = match (city, locality) {
            (Some(city), _) => (city, false),
            (None, Some(loc)) => (loc, true),
            (None, None) => continue,
        };

        let lat = get(idx_lat)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(fallback_lat);
        let lon = get(idx_lon)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(fallback_lon);

        out.push(ReversePlace {
            id,
            name,
            is_locality,
            lat,
            lon,
        });
    }
    out
}

fn is_in_france(lat: f64, lon: f64) -> bool {
    (41.2..=51.2).contains(&lat) && (-5.3..=9.7).contains(&lon)
}

fn post_batch_reverse_csv(endpoints: &[&str], csv_body: &str) -> Option<String> {
    let boundary = "----CampingBanReverseBoundary98765";
    let multipart = format!(
        "--{boundary}\r\n\
         Content-Disposition: form-data; name=\"data\"; filename=\"campsites.csv\"\r\n\
         Content-Type: text/csv\r\n\r\n\
         {csv_body}\r\n\
         --{boundary}--\r\n"
    );

    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .build()
        .new_agent();

    for &url in endpoints {
        let resp = agent
            .post(url)
            .header(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(multipart.as_bytes());
        if let Ok(mut response) = resp
            && let Ok(text) = response.body_mut().read_to_string()
        {
            return Some(text);
        }
    }
    None
}

#[derive(Debug, PartialEq)]
struct ReverseRow {
    id: usize,
    street_line: Option<String>,
    postcode: Option<String>,
    city: Option<String>,
}

fn parse_reverse_csv(csv: &str) -> Vec<ReverseRow> {
    let mut lines = csv.lines();
    let Some(header_line) = lines.next() else {
        return Vec::new();
    };
    let headers = split_csv_line(header_line);
    let col = |name: &str| headers.iter().position(|h| h.trim() == name);

    let Some(idx_id) = col("id") else {
        return Vec::new();
    };
    let idx_status = col("result_status");
    let idx_dist = col("result_distance");
    let idx_type = col("result_type");
    let idx_name = col("result_name");
    let idx_street = col("result_street");
    let idx_postcode = col("result_postcode");
    let idx_city = col("result_city");

    let mut out = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        let get = |idx: Option<usize>| {
            idx.and_then(|i| cols.get(i))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };

        if let Some(status) = get(idx_status)
            && status != "ok"
        {
            continue;
        }
        if let Some(dist_str) = get(idx_dist)
            && let Ok(dist) = dist_str.parse::<f64>()
            && dist > MAX_DISTANCE_METERS
        {
            continue;
        }
        let Some(id) = cols
            .get(idx_id)
            .and_then(|s| s.trim().parse::<usize>().ok())
        else {
            continue;
        };

        let result_type = get(idx_type);
        let street_line = match result_type.as_deref() {
            Some("municipality") => None,
            _ => get(idx_name).or_else(|| get(idx_street)),
        };

        out.push(ReverseRow {
            id,
            street_line,
            postcode: get(idx_postcode),
            city: get(idx_city),
        });
    }
    out
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(ch);
            }
        } else {
            match ch {
                '"' => in_quotes = true,
                ',' => {
                    fields.push(std::mem::take(&mut cur));
                }
                '\r' => {}
                other => cur.push(other),
            }
        }
    }
    fields.push(cur);
    fields
}
