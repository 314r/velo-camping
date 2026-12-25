use crate::gpx::{GpxTrack, Side, haversine_km};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
}

impl GeoPoint {
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        (lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon))
        .then_some(Self { lat, lon })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataSource {
    Osm,
    DataTourisme,
    Merged,
}

impl DataSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Osm => "OpenStreetMap",
            Self::DataTourisme => "DATAtourisme",
            Self::Merged => "OSM + DATAtourisme",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Osm => "OSM",
            Self::DataTourisme => "DT",
            Self::Merged => "OSM+DT",
        }
    }
}

/// Inclusive calendar season span (month 1..=12, day 1..=31).
/// Supports wrap-around seasons such as Dec 1 – Mar 15.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OpeningPeriod {
    pub start_month: u8,
    pub start_day: u8,
    pub end_month: u8,
    pub end_day: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenStatus {
    Open,
    Closed,
    Unknown,
}

impl OpeningPeriod {
    pub fn new(start_month: u8, start_day: u8, end_month: u8, end_day: u8) -> Option<Self> {
        if !(1..=12).contains(&start_month) || !(1..=12).contains(&end_month) {
            return None;
        }
        let sd = start_day.clamp(1, days_in_month(start_month));
        let ed = end_day.clamp(1, days_in_month(end_month));
        Some(Self {
            start_month,
            start_day: sd,
            end_month,
            end_day: ed,
        })
    }

    pub const fn year_round() -> Self {
        Self {
            start_month: 1,
            start_day: 1,
            end_month: 12,
            end_day: 31,
        }
    }

    pub fn is_year_round(self) -> bool {
        let s = day_of_year(self.start_month, self.start_day);
        let e = day_of_year(self.end_month, self.end_day);
        if s <= e {
            e - s >= 355
        } else {
            (366 - s) + e >= 355
        }
    }

    pub fn contains(self, month: u8, day: u8) -> bool {
        let target = day_of_year(month, day);
        let start = day_of_year(self.start_month, self.start_day);
        let end = day_of_year(self.end_month, self.end_day);
        if start <= end {
            target >= start && target <= end
        } else {
            // Wrap-around across New Year (e.g. Dec 1 – Mar 15)
            target >= start || target <= end
        }
    }

    pub fn overlaps_month(self, month: u8) -> bool {
        if !(1..=12).contains(&month) {
            return false;
        }
        let m_start = day_of_year(month, 1);
        let m_end = day_of_year(month, days_in_month(month));
        let start = day_of_year(self.start_month, self.start_day);
        let end = day_of_year(self.end_month, self.end_day);
        if start <= end {
            start <= m_end && end >= m_start
        } else {
            // [start..=366] U [1..=end]
            m_end >= start || m_start <= end
        }
    }

    pub fn format_short(self) -> String {
        if self.is_year_round() {
            return "Year-round".into();
        }
        format!(
            "{:02} {} – {:02} {}",
            self.start_day,
            month_short(self.start_month),
            self.end_day,
            month_short(self.end_month)
        )
    }
}

pub fn days_in_month(month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 29,
        _ => 31,
    }
}

fn day_of_year(month: u8, day: u8) -> u16 {
    const CUMULATIVE: [u16; 12] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];
    let m = month.clamp(1, 12);
    let d = day.clamp(1, days_in_month(m));
    CUMULATIVE[(m - 1) as usize] + u16::from(d)
}

pub fn month_short(month: u8) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "?",
    }
}

pub fn month_full(month: u8) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "?",
    }
}

pub fn format_opening_periods(periods: &[OpeningPeriod]) -> Option<String> {
    if periods.is_empty() {
        return None;
    }
    if periods.iter().any(|p| p.is_year_round()) {
        return Some("Year-round".into());
    }
    let formatted: Vec<String> = periods.iter().map(|p| p.format_short()).collect();
    Some(formatted.join(", "))
}

/// Parses common OpenStreetMap `opening_hours` strings into structured calendar
/// opening periods (supports `24/7`, English/French month ranges, and `DD/MM-DD/MM`).
pub fn parse_osm_opening_periods(raw: &str) -> Vec<OpeningPeriod> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lower = strip_accents(&trimmed.to_lowercase());
    if lower == "24/7"
        || lower.starts_with("24/7 ")
        || lower.contains("toute l'annee")
        || lower.contains("year-round")
        || lower.contains("jan-dec")
        || lower.contains("janvier-decembre")
    {
        return vec![OpeningPeriod::year_round()];
    }

    let mut periods = Vec::new();
    for segment in lower.split([';', ',']) {
        let seg = segment.trim();
        if seg.is_empty() {
            continue;
        }
        if let Some(p) = parse_date_range_segment(seg)
            && !periods.contains(&p)
        {
            periods.push(p);
        }
    }
    periods.sort();
    periods
}

fn parse_date_range_segment(seg: &str) -> Option<OpeningPeriod> {
    // Split on '-' or '–' / 'au'
    let (left, right) = seg
        .split_once('-')
        .or_else(|| seg.split_once('–'))
        .or_else(|| seg.split_once(" au "))?;
    let (sm, sd) = parse_month_day_endpoint(left.trim(), true)?;
    let (em, ed) = parse_month_day_endpoint(right.trim(), false)?;
    OpeningPeriod::new(sm, sd, em, ed)
}

fn parse_month_day_endpoint(part: &str, is_start: bool) -> Option<(u8, u8)> {
    // Numeric DD/MM or DD.MM (optionally followed by hours/weekdays)
    let first_tok = part.split_whitespace().next()?;
    if let Some((a, b)) = first_tok
        .split_once('/')
        .or_else(|| first_tok.split_once('.'))
        && let (Ok(d), Ok(m)) = (a.parse::<u8>(), b.parse::<u8>())
        && (1..=12).contains(&m)
        && (1..=31).contains(&d)
    {
        return Some((m, d));
    }

    let tokens: Vec<&str> = part
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(3)
        .collect();
    if tokens.is_empty() {
        return None;
    }

    // "Apr 15" or "Apr"
    if let Some(m) = parse_month_name(tokens[0]) {
        let d = tokens
            .get(1)
            .and_then(|t| t.parse::<u8>().ok())
            .filter(|&d| (1..=31).contains(&d))
            .unwrap_or_else(|| if is_start { 1 } else { days_in_month(m) });
        return Some((m, d));
    }

    // "15 Apr" or "15 avril"
    if let Ok(d) = tokens[0].parse::<u8>()
        && (1..=31).contains(&d)
        && let Some(&m_tok) = tokens.get(1)
        && let Some(m) = parse_month_name(m_tok)
    {
        return Some((m, d));
    }

    None
}

fn parse_month_name(tok: &str) -> Option<u8> {
    match tok {
        "jan" | "january" | "janvier" | "janv" => Some(1),
        "feb" | "february" | "fevrier" | "fevr" | "fev" => Some(2),
        "mar" | "march" | "mars" => Some(3),
        "apr" | "april" | "avril" | "avr" => Some(4),
        "may" | "mai" => Some(5),
        "jun" | "june" | "juin" => Some(6),
        "jul" | "july" | "juillet" | "juil" => Some(7),
        "aug" | "august" | "aout" => Some(8),
        "sep" | "sept" | "september" | "septembre" => Some(9),
        "oct" | "october" | "octobre" => Some(10),
        "nov" | "november" | "novembre" => Some(11),
        "dec" | "december" | "decembre" => Some(12),
        _ => None,
    }
}

/// Parses a user-entered `DD/MM` (or `DD-MM`, `DD.MM`) date string.
pub fn parse_user_day_month(input: &str) -> Option<(u8, u8)> {
    let clean = input.trim();
    if clean.is_empty() {
        return None;
    }
    let (d_str, m_str) = clean
        .split_once('/')
        .or_else(|| clean.split_once('-'))
        .or_else(|| clean.split_once('.'))?;
    let day: u8 = d_str.trim().parse().ok()?;
    let month: u8 = m_str.trim().parse().ok()?;
    if (1..=12).contains(&month) && (1..=days_in_month(month)).contains(&day) {
        Some((month, day))
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Campsite {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub website: Option<String>,
    pub address: Option<String>,
    pub postcode: Option<String>,
    pub city: Option<String>,
    pub stars: Option<u8>,
    pub municipal: bool,
    pub tents: Option<bool>,
    pub campervan_only: bool,
    pub opening_hours: Option<String>,
    #[serde(default)]
    pub opening_periods: Vec<OpeningPeriod>,
    pub source: DataSource,
    pub osm_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchedCampsite {
    pub campsite: Campsite,
    pub route_km: f64,
    pub detour_km: f64,
    pub side: Side,
}

impl Campsite {
    pub fn has_phone(&self) -> bool {
        self.phone.as_deref().is_some_and(|p| !p.trim().is_empty())
    }

    pub fn display_city(&self) -> Option<String> {
        match (&self.postcode, &self.city) {
            (Some(pc), Some(city)) if !pc.is_empty() && !city.is_empty() => {
                Some(format!("{pc} {city}"))
            }
            (_, Some(city)) if !city.is_empty() => Some(city.clone()),
            (Some(pc), _) if !pc.is_empty() => Some(pc.clone()),
            _ => None,
        }
    }

    pub fn full_address(&self) -> Option<String> {
        let street = self
            .address
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let city = self.display_city();
        match (street, city) {
            (Some(addr), Some(city)) => {
                let addr_norm = strip_accents(&addr.to_lowercase());
                let city_norm = strip_accents(&city.to_lowercase());
                if addr_norm.contains(&city_norm) {
                    Some(addr.to_owned())
                } else {
                    Some(format!("{addr}, {city}"))
                }
            }
            (Some(addr), None) => Some(addr.to_owned()),
            (None, Some(city)) => Some(city),
            (None, None) => None,
        }
    }

    pub fn opening_summary(&self) -> Option<String> {
        format_opening_periods(&self.opening_periods).or_else(|| self.opening_hours.clone())
    }

    pub fn open_status_on(&self, month: u8, day: u8) -> OpenStatus {
        if self.opening_periods.is_empty() {
            return OpenStatus::Unknown;
        }
        if self.opening_periods.iter().any(|p| p.contains(month, day)) {
            OpenStatus::Open
        } else {
            OpenStatus::Closed
        }
    }

    pub fn open_status_in_month(&self, month: u8) -> OpenStatus {
        if self.opening_periods.is_empty() {
            return OpenStatus::Unknown;
        }
        if self.opening_periods.iter().any(|p| p.overlaps_month(month)) {
            OpenStatus::Open
        } else {
            OpenStatus::Closed
        }
    }

    pub fn year_round_status(&self) -> OpenStatus {
        if self.opening_periods.is_empty() {
            return OpenStatus::Unknown;
        }
        if self.opening_periods.iter().any(|p| p.is_year_round()) {
            OpenStatus::Open
        } else {
            OpenStatus::Closed
        }
    }

    pub fn matches_search(&self, terms: &[String]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {} {}",
            self.name,
            self.city.as_deref().unwrap_or(""),
            self.postcode.as_deref().unwrap_or(""),
            self.address.as_deref().unwrap_or(""),
            self.phone.as_deref().unwrap_or(""),
        )
        .to_lowercase();
        let haystack_norm = strip_accents(&haystack);
        terms.iter().all(|term| {
            let t = strip_accents(term);
            haystack.contains(term.as_str()) || haystack_norm.contains(&t)
        })
    }
}

/// Checks if a name or description indicates an excluded category:
/// naturist camp, youth hostel, or non-campsite gîte/refuge.
pub fn is_excluded_by_text(name: &str, description: &str) -> bool {
    let combined = strip_accents(&format!("{name} {description}").to_lowercase());

    if combined.contains("naturist") || combined.contains("nudist") || combined.contains("fkk") {
        return true;
    }

    if combined.contains("auberge de jeunesse")
        || combined.contains("auberges de jeunesse")
        || combined.contains("youth hostel")
        || combined.contains("centre international de sejour")
        || combined.contains("hostelling international")
    {
        return true;
    }

    let name_norm = strip_accents(&name.to_lowercase());
    let mentions_camping = name_norm.contains("camping")
        || name_norm.contains("camp ")
        || name_norm.starts_with("camp")
        || name_norm.contains("aire naturelle");
    if !mentions_camping {
        for kw in [
            "gite ",
            "gites ",
            "gite-",
            "gite d'etape",
            "gite rural",
            "chambre d'hote",
            "chambres d'hote",
            "refuge ",
            "hotel ",
            "parc residentiel de loisirs",
            "village vacances",
            "residence de tourisme",
        ] {
            if name_norm.contains(kw) || name_norm == kw.trim() {
                return true;
            }
        }
    }

    false
}

/// Detects campervan-only parking areas (*aires de camping-car*) that are not
/// traditional tent campsites.
pub fn is_campervan_only_name(name: &str, tents: Option<bool>) -> bool {
    if tents == Some(false) {
        return true;
    }
    if tents == Some(true) {
        return false;
    }
    let norm = strip_accents(&name.to_lowercase());
    let looks_like_aire = norm.contains("aire de camping-car")
        || norm.contains("aire camping-car")
        || norm.contains("aire de camping car")
        || norm.contains("aire camping car")
        || norm.contains("camping-car park")
        || norm.contains("camping car park")
        || norm.contains("stationnement camping-car")
        || norm.contains("aire de services camping-car")
        || norm.contains("aire de service camping-car")
        || norm.contains("aires de camping-car")
        || norm.starts_with("aire cc ")
        || norm.starts_with("aire c-car");
    looks_like_aire && !norm.contains("camping de mon village")
}

/// Normalizes phone numbers into a clean, readable format (e.g. `+33 2 54 20 46 96`).
pub fn normalize_phone(raw: &str) -> Option<String> {
    let mut normalized = Vec::new();
    for part in raw.split([';', '/', '|']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(clean) = normalize_single_phone(trimmed)
            && !normalized.contains(&clean)
        {
            normalized.push(clean);
        }
    }
    (!normalized.is_empty()).then(|| normalized.join(" / "))
}

fn normalize_single_phone(raw: &str) -> Option<String> {
    let cleaned = raw.replace("(0)", "").replace("( 0 )", "");
    let has_plus = cleaned.trim_start().starts_with('+');
    let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 7 {
        return None;
    }

    if !has_plus && digits.len() == 10 && digits.starts_with('0') && !digits.starts_with("00") {
        return Some(format_french_9(&digits[1..]));
    }
    if !has_plus && digits.starts_with("0033") {
        let rest = digits[4..].trim_start_matches('0');
        if rest.len() == 9 {
            return Some(format_french_9(rest));
        }
    }
    if has_plus && digits.starts_with("33") {
        let rest = digits[2..].trim_start_matches('0');
        if rest.len() == 9 {
            return Some(format_french_9(rest));
        }
    }

    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

fn format_french_9(d: &str) -> String {
    format!(
        "+33 {} {} {} {} {}",
        &d[0..1],
        &d[1..3],
        &d[3..5],
        &d[5..7],
        &d[7..9]
    )
}

pub fn normalize_website(raw: &str) -> Option<String> {
    let first = raw
        .split([';', '|'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if first.starts_with("http://") || first.starts_with("https://") {
        Some(first.to_owned())
    } else if first.contains('.') && !first.contains(' ') {
        Some(format!("https://{first}"))
    } else {
        None
    }
}

/// Deduplicates nearby campsites (both OSM node+way duplicates and OSM+DATAtourisme
/// cross-source overlaps), merging fields to maximize phone & opening-date completeness.
pub fn deduplicate_and_merge(mut items: Vec<Campsite>) -> Vec<Campsite> {
    items.sort_by(|a, b| {
        richness_score(b)
            .cmp(&richness_score(a))
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut kept: Vec<Campsite> = Vec::with_capacity(items.len());
    let mut kept_tokens: Vec<HashSet<String>> = Vec::with_capacity(items.len());

    for item in items {
        let tokens = significant_tokens(&item.name);
        let mut merged_into = None;

        for (idx, existing) in kept.iter().enumerate() {
            if (existing.lat - item.lat).abs() > 0.0035 || (existing.lon - item.lon).abs() > 0.005 {
                continue;
            }
            let dist_km = haversine_km(existing.lat, existing.lon, item.lat, item.lon);
            if dist_km > 0.30 {
                continue;
            }

            let same_phone = existing.phone.is_some() && existing.phone == item.phone;
            let name_match = names_match(&existing.name, &item.name, &kept_tokens[idx], &tokens);
            let unnamed_overlap =
                dist_km <= 0.10 && (is_unnamed(&existing.name) || is_unnamed(&item.name));

            if same_phone || (dist_km <= 0.25 && name_match) || unnamed_overlap {
                merged_into = Some(idx);
                break;
            }
        }

        if let Some(idx) = merged_into {
            merge_into(&mut kept[idx], item);
            kept_tokens[idx] = significant_tokens(&kept[idx].name);
        } else {
            kept_tokens.push(tokens);
            kept.push(item);
        }
    }

    kept
}

fn richness_score(c: &Campsite) -> u8 {
    let mut score = 0u8;
    if !is_unnamed(&c.name) {
        score += 4;
    }
    if c.has_phone() {
        score += 4;
    }
    if !c.opening_periods.is_empty() {
        score += 2;
    }
    if c.website.is_some() {
        score += 2;
    }
    if c.stars.is_some() {
        score += 1;
    }
    if c.city.is_some() {
        score += 1;
    }
    if c.email.is_some() {
        score += 1;
    }
    if c.source == DataSource::Osm {
        score += 1;
    }
    score
}

fn merge_into(dst: &mut Campsite, src: Campsite) {
    if dst.source != src.source {
        dst.source = DataSource::Merged;
    }
    if is_unnamed(&dst.name) && !is_unnamed(&src.name) {
        dst.name = src.name;
    }
    if dst.phone.is_none() {
        dst.phone = src.phone;
    }
    if dst.email.is_none() {
        dst.email = src.email;
    }
    if dst.website.is_none() {
        dst.website = src.website;
    }
    if dst.address.is_none() {
        dst.address = src.address;
    }
    if dst.postcode.is_none() {
        dst.postcode = src.postcode;
    }
    if dst.city.is_none() {
        dst.city = src.city;
    }
    if dst.stars.is_none() {
        dst.stars = src.stars;
    }
    if dst.opening_hours.is_none() {
        dst.opening_hours = src.opening_hours;
    }
    for p in src.opening_periods {
        if !dst.opening_periods.contains(&p) {
            dst.opening_periods.push(p);
        }
    }
    dst.opening_periods.sort();
    if dst.osm_url.is_none() {
        dst.osm_url = src.osm_url;
    }
    dst.municipal |= src.municipal;
    if dst.tents.is_none() {
        dst.tents = src.tents;
    }
    dst.campervan_only &= src.campervan_only;
}

fn is_unnamed(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    n.is_empty() || n == "camping" || n == "unnamed campsite" || n == "camping sans nom"
}

fn significant_tokens(name: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "camping",
        "camp",
        "municipal",
        "municipale",
        "aire",
        "naturelle",
        "de",
        "du",
        "des",
        "la",
        "le",
        "les",
        "l",
        "d",
        "au",
        "aux",
        "en",
        "sur",
        "et",
        "a",
        "chez",
        "domaine",
        "ferme",
        "flower",
        "huttopia",
        "yelloh",
        "village",
    ];
    strip_accents(&name.to_lowercase())
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2 && !STOP.contains(w))
        .map(str::to_owned)
        .collect()
}

fn names_match(a: &str, b: &str, ta: &HashSet<String>, tb: &HashSet<String>) -> bool {
    let na = strip_accents(&a.to_lowercase());
    let nb = strip_accents(&b.to_lowercase());
    if na == nb || na.contains(&nb) || nb.contains(&na) {
        return true;
    }
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let inter = ta.intersection(tb).count();
    let min_len = ta.len().min(tb.len());
    inter * 2 >= min_len && inter >= 1
}

/// Matches filtered & deduplicated campsites against `track` within `radius_km`,
/// sorted along the route from start to finish.
pub fn match_campsites_to_track(
    candidates: Vec<Campsite>,
    track: &GpxTrack,
    radius_km: f64,
    exclude_campervan_only: bool,
) -> Vec<MatchedCampsite> {
    let near_bbox: Vec<Campsite> = candidates
        .into_iter()
        .filter(|c| track.bbox.contains_padded(c.lat, c.lon, radius_km + 0.5))
        .filter(|c| !is_excluded_by_text(&c.name, ""))
        .filter(|c| !(exclude_campervan_only && c.campervan_only))
        .collect();

    let deduped = deduplicate_and_merge(near_bbox);

    let mut matched: Vec<MatchedCampsite> = deduped
        .into_iter()
        .filter(|c| !(exclude_campervan_only && c.campervan_only))
        .filter_map(|campsite| {
            let m = track.project(campsite.lat, campsite.lon, radius_km)?;
            Some(MatchedCampsite {
                campsite,
                route_km: m.route_km,
                detour_km: m.detour_km,
                side: m.side,
            })
        })
        .collect();

    matched.sort_by(|a, b| {
        a.route_km
            .total_cmp(&b.route_km)
            .then_with(|| a.detour_km.total_cmp(&b.detour_km))
            .then_with(|| a.campsite.name.cmp(&b.campsite.name))
    });
    matched
}

pub fn strip_accents(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'œ' => 'o',
            'æ' => 'a',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_camp(
        name: &str,
        lat: f64,
        lon: f64,
        phone: Option<&str>,
        source: DataSource,
    ) -> Campsite {
        Campsite {
            id: format!("{name}-{lat}"),
            name: name.to_owned(),
            lat,
            lon,
            phone: phone.and_then(normalize_phone),
            email: None,
            website: None,
            address: None,
            postcode: None,
            city: Some("Blois".to_owned()),
            stars: None,
            municipal: false,
            tents: None,
            campervan_only: false,
            opening_hours: None,
            opening_periods: Vec::new(),
            source,
            osm_url: None,
        }
    }

    #[test]
    fn normalizes_french_and_international_phones() {
        assert_eq!(
            normalize_phone("02 54 20 46 96").as_deref(),
            Some("+33 2 54 20 46 96")
        );
        assert_eq!(
            normalize_phone("+33 (0)6.12.34.56.78").as_deref(),
            Some("+33 6 12 34 56 78")
        );
        assert_eq!(
            normalize_phone("+33238883939").as_deref(),
            Some("+33 2 38 88 39 39")
        );
        assert_eq!(
            normalize_phone("0033247526881").as_deref(),
            Some("+33 2 47 52 68 81")
        );
        assert_eq!(
            normalize_phone("+49 30 1234567").as_deref(),
            Some("+49 30 1234567")
        );
        assert_eq!(normalize_phone("nope"), None);
    }

    #[test]
    fn parses_opening_periods_and_evaluates_dates() {
        let p = parse_osm_opening_periods("Apr 15-Oct 05");
        assert_eq!(p.len(), 1);
        assert!(p[0].contains(4, 15));
        assert!(p[0].contains(7, 20));
        assert!(!p[0].contains(4, 14));
        assert!(!p[0].contains(11, 1));
        assert!(p[0].overlaps_month(4));
        assert!(p[0].overlaps_month(10));
        assert!(!p[0].overlaps_month(11));

        let fr = parse_osm_opening_periods("01/05-30/09");
        assert_eq!(fr, vec![OpeningPeriod::new(5, 1, 9, 30).unwrap()]);

        let winter = OpeningPeriod::new(12, 3, 3, 7).unwrap();
        assert!(winter.contains(12, 25));
        assert!(winter.contains(1, 15));
        assert!(!winter.contains(6, 1));

        let yr = parse_osm_opening_periods("24/7");
        assert!(yr[0].is_year_round());
        assert_eq!(format_opening_periods(&yr).as_deref(), Some("Year-round"));

        assert_eq!(parse_user_day_month("15/06"), Some((6, 15)));
        assert_eq!(parse_user_day_month("31/02"), None);
    }

    #[test]
    fn excludes_naturists_gites_and_youth_hostels() {
        assert!(is_excluded_by_text("Camping Naturiste La Sablière", ""));
        assert!(is_excluded_by_text(
            "Domaine de Bélézy",
            "Centre naturiste familial"
        ));
        assert!(is_excluded_by_text("Auberge de Jeunesse HI Orléans", ""));
        assert!(is_excluded_by_text("Gîte d'étape du Moulin", ""));
        assert!(is_excluded_by_text("Refuge du Col", ""));

        assert!(!is_excluded_by_text("Camping Municipal des Cèdres", ""));
        assert!(!is_excluded_by_text("Aire Naturelle de la Plage", ""));
        assert!(!is_excluded_by_text("Camping à la Ferme du Plessis", ""));
    }

    #[test]
    fn detects_campervan_only_areas() {
        assert!(is_campervan_only_name(
            "Aire camping-car de Saint Avertin",
            None
        ));
        assert!(is_campervan_only_name("Camping-Car Park de Saumur", None));
        assert!(is_campervan_only_name("Camping du Lac", Some(false)));
        assert!(!is_campervan_only_name("Camping Municipal de Blois", None));
        assert!(!is_campervan_only_name(
            "Aire camping-car de Test",
            Some(true)
        ));
    }

    #[test]
    fn deduplicates_osm_node_and_way_and_merges_datatourisme_phone_and_dates() {
        let osm_node = sample_camp(
            "Camping Municipal Gaston Marchand",
            47.8950,
            1.8620,
            None,
            DataSource::Osm,
        );
        let osm_way = sample_camp(
            "Camping Municipal Gaston Marchand",
            47.8951,
            1.8627,
            Some("+33 2 38 88 39 39"),
            DataSource::Osm,
        );
        let mut dt = sample_camp(
            "Camping Gaston Marchand",
            47.8952,
            1.8625,
            Some("0238883939"),
            DataSource::DataTourisme,
        );
        dt.email = Some("contact@gaston.fr".to_owned());
        dt.stars = Some(2);
        dt.opening_periods = vec![OpeningPeriod::new(4, 1, 10, 15).unwrap()];

        let merged = deduplicate_and_merge(vec![osm_node, osm_way, dt]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].source, DataSource::Merged);
        assert_eq!(merged[0].phone.as_deref(), Some("+33 2 38 88 39 39"));
        assert_eq!(merged[0].email.as_deref(), Some("contact@gaston.fr"));
        assert_eq!(merged[0].stars, Some(2));
        assert_eq!(merged[0].open_status_on(6, 15), OpenStatus::Open);
        assert_eq!(merged[0].open_status_on(12, 15), OpenStatus::Closed);
    }
}
