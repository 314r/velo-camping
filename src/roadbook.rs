use crate::{
    campsite::{MatchedCampsite, normalize_ascii_lower},
    checked::RoadbookFontPercent,
    gpx::{GpxTrack, haversine_km},
};
use serde::{Deserialize, Serialize};
use std::{fmt::Write, path::Path};

pub const DEFAULT_STEP_KM: f64 = 7.0;
pub const STEP_PRESETS: [f64; 5] = [5.0, 7.0, 10.0, 15.0, 20.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaceKind {
    City,
    Town,
    Village,
    Suburb,
    Hamlet,
    Locality,
}

impl PlaceKind {
    pub fn max_detour_km(self) -> f64 {
        match self {
            Self::City => 3.0,
            Self::Town => 2.5,
            Self::Village => 2.0,
            Self::Suburb => 1.5,
            Self::Hamlet => 1.0,
            Self::Locality => 0.65,
        }
    }

    fn step_penalty_km(self) -> f64 {
        match self {
            Self::City | Self::Town | Self::Village => 0.0,
            Self::Suburb => 0.4,
            Self::Hamlet => 1.2,
            Self::Locality => 2.0,
        }
    }

    fn endpoint_penalty_km(self) -> f64 {
        match self {
            Self::City | Self::Town | Self::Village => 0.0,
            Self::Suburb => 0.3,
            Self::Hamlet => 0.9,
            Self::Locality => 1.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedPlace {
    pub name: String,
    pub kind: PlaceKind,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoadbookStop {
    pub name: String,
    pub kind: Option<PlaceKind>,
    pub route_km: f64,
    pub detour_km: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoadbookLeg {
    pub index: usize,
    pub from: RoadbookStop,
    pub to: RoadbookStop,
    pub distance_km: f64,
    pub cumulative_km: f64,
    pub campsites: Vec<MatchedCampsite>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Roadbook {
    pub title: String,
    pub total_km: f64,
    pub step_km: f64,
    pub corridor_km: f64,
    pub font_percent: u32,
    pub legs: Vec<RoadbookLeg>,
    pub total_campsites: usize,
    pub campsites_with_phone: usize,
    pub using_fallback_places: bool,
}

impl Roadbook {
    pub fn with_font_percent(mut self, percent: RoadbookFontPercent) -> Self {
        self.font_percent = percent.get();
        self
    }

    pub fn font_scale(&self) -> f32 {
        (self.font_percent.clamp(
            RoadbookFontPercent::MIN.get(),
            RoadbookFontPercent::MAX.get(),
        ) as f32)
            / 100.0
    }
}

#[derive(Clone, Debug)]
struct ProjectedPlace {
    name: String,
    name_norm: String,
    kind: PlaceKind,
    route_km: f64,
    detour_km: f64,
}

pub fn build_roadbook(
    track: &GpxTrack,
    places: &[NamedPlace],
    campsites: &[MatchedCampsite],
    step_km: f64,
    corridor_km: f64,
) -> Roadbook {
    let step_km = if step_km.is_finite() {
        step_km.clamp(1.0, 50.0)
    } else {
        DEFAULT_STEP_KM
    };

    let mut raw_places: Vec<NamedPlace> = places.to_vec();
    for wpt in &track.waypoints {
        raw_places.push(NamedPlace {
            name: wpt.name.clone(),
            kind: PlaceKind::Hamlet,
            lat: wpt.lat,
            lon: wpt.lon,
        });
    }

    let using_fallback_places = raw_places.is_empty();
    let mut candidates = project_candidates(track, &raw_places);
    if candidates.is_empty() {
        candidates = fallback_candidates_from_campsites(campsites);
    }

    let start_stop = pick_endpoint_stop(
        track.points.first().map(|p| (p.lat, p.lon)),
        0.0,
        "Start",
        &raw_places,
        &candidates,
    );
    let end_stop = pick_endpoint_stop(
        track.points.last().map(|p| (p.lat, p.lon)),
        track.total_km,
        "Finish",
        &raw_places,
        &candidates,
    );

    let stops = select_stops(track.total_km, step_km, start_stop, end_stop, &candidates);

    let mut sorted_campsites: Vec<MatchedCampsite> = campsites.to_vec();
    sorted_campsites.sort_by(|a, b| {
        a.route_km
            .total_cmp(&b.route_km)
            .then_with(|| a.detour_km.total_cmp(&b.detour_km))
            .then_with(|| a.campsite.name.cmp(&b.campsite.name))
    });

    let leg_count = stops.len().saturating_sub(1);
    let mut legs = Vec::with_capacity(leg_count);
    let mut camp_cursor = 0usize;

    for (idx, pair) in stops.windows(2).enumerate() {
        let from = pair[0].clone();
        let to = pair[1].clone();
        let distance_km = (to.route_km - from.route_km).max(0.0);
        let cumulative_km = to.route_km;
        let is_last = idx + 1 == leg_count;

        let mut leg_campsites = Vec::new();
        while camp_cursor < sorted_campsites.len() {
            if is_last || sorted_campsites[camp_cursor].route_km <= to.route_km + 1e-6 {
                leg_campsites.push(sorted_campsites[camp_cursor].clone());
                camp_cursor += 1;
            } else {
                break;
            }
        }

        legs.push(RoadbookLeg {
            index: idx + 1,
            from,
            to,
            distance_km,
            cumulative_km,
            campsites: leg_campsites,
        });
    }

    let total_campsites = sorted_campsites.len();
    let campsites_with_phone = sorted_campsites
        .iter()
        .filter(|m| m.campsite.has_phone())
        .count();

    Roadbook {
        title: track.name.clone(),
        total_km: track.total_km,
        step_km,
        corridor_km,
        font_percent: RoadbookFontPercent::default().get(),
        legs,
        total_campsites,
        campsites_with_phone,
        using_fallback_places,
    }
}

fn project_candidates(track: &GpxTrack, places: &[NamedPlace]) -> Vec<ProjectedPlace> {
    let mut projected = Vec::new();
    for place in places {
        let name = place.name.trim();
        if name.is_empty() {
            continue;
        }
        let name_norm = normalize_ascii_lower(name);
        for pass in track.project_all_passes(place.lat, place.lon, place.kind.max_detour_km(), 5.0)
        {
            projected.push(ProjectedPlace {
                name: name.to_owned(),
                name_norm: name_norm.clone(),
                kind: place.kind,
                route_km: pass.route_km,
                detour_km: pass.detour_km,
            });
        }
    }
    deduplicate_projected(projected)
}

fn fallback_candidates_from_campsites(campsites: &[MatchedCampsite]) -> Vec<ProjectedPlace> {
    let mut projected = Vec::new();
    for m in campsites {
        let Some(city) = m
            .campsite
            .city
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        projected.push(ProjectedPlace {
            name: city.to_owned(),
            name_norm: normalize_ascii_lower(city),
            kind: PlaceKind::Village,
            route_km: m.route_km,
            detour_km: m.detour_km,
        });
    }
    deduplicate_projected(projected)
}

fn deduplicate_projected(mut projected: Vec<ProjectedPlace>) -> Vec<ProjectedPlace> {
    projected.sort_by(|a, b| {
        a.route_km
            .total_cmp(&b.route_km)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.detour_km.total_cmp(&b.detour_km))
    });

    let mut kept: Vec<ProjectedPlace> = Vec::with_capacity(projected.len());
    for item in projected {
        let dup = kept.iter_mut().find(|existing| {
            existing.name_norm == item.name_norm && (existing.route_km - item.route_km).abs() <= 3.0
        });
        if let Some(existing) = dup {
            let better = item.kind < existing.kind
                || (item.kind == existing.kind && item.detour_km < existing.detour_km);
            if better {
                *existing = item;
            }
        } else {
            kept.push(item);
        }
    }
    kept.sort_by(|a, b| a.route_km.total_cmp(&b.route_km));
    kept
}

fn pick_endpoint_stop(
    endpoint_coord: Option<(f64, f64)>,
    route_km: f64,
    fallback_label: &str,
    raw_places: &[NamedPlace],
    candidates: &[ProjectedPlace],
) -> RoadbookStop {
    let mut best: Option<(f64, PlaceKind, f64, String)> = None;

    if let Some((lat, lon)) = endpoint_coord {
        for place in raw_places {
            let name = place.name.trim();
            if name.is_empty() {
                continue;
            }
            let dist = haversine_km(lat, lon, place.lat, place.lon);
            let limit = place.kind.max_detour_km().max(2.5);
            if dist > limit {
                continue;
            }
            let score = dist + place.kind.endpoint_penalty_km();
            let take = match &best {
                None => true,
                Some((best_score, best_kind, best_dist, _)) => {
                    score < *best_score - 1e-6
                        || ((score - *best_score).abs() <= 1e-6
                            && (place.kind < *best_kind
                                || (place.kind == *best_kind && dist < *best_dist)))
                }
            };
            if take {
                best = Some((score, place.kind, dist, name.to_owned()));
            }
        }
    }

    if best.is_none() {
        for cand in candidates {
            let along = (cand.route_km - route_km).abs();
            if along > 2.5 {
                continue;
            }
            let dist = along.hypot(cand.detour_km);
            let score = dist + cand.kind.endpoint_penalty_km();
            let take = match &best {
                None => true,
                Some((best_score, best_kind, best_dist, _)) => {
                    score < *best_score - 1e-6
                        || ((score - *best_score).abs() <= 1e-6
                            && (cand.kind < *best_kind
                                || (cand.kind == *best_kind && dist < *best_dist)))
                }
            };
            if take {
                best = Some((score, cand.kind, dist, cand.name.clone()));
            }
        }
    }

    match best {
        Some((_, kind, detour_km, name)) => RoadbookStop {
            name,
            kind: Some(kind),
            route_km,
            detour_km,
        },
        None => RoadbookStop {
            name: fallback_label.to_owned(),
            kind: None,
            route_km,
            detour_km: 0.0,
        },
    }
}

fn select_stops(
    total_km: f64,
    step_km: f64,
    start_stop: RoadbookStop,
    end_stop: RoadbookStop,
    candidates: &[ProjectedPlace],
) -> Vec<RoadbookStop> {
    let mut stops = vec![start_stop];
    let mut current_km = 0.0;
    let mut current_name_norm = normalize_ascii_lower(&stops[0].name);
    let end_name_norm = normalize_ascii_lower(&end_stop.name);

    let min_leg = (step_km * 0.35).max(1.0);
    let max_final_leg = step_km * 1.35;

    while total_km - current_km > max_final_leg {
        let target_km = current_km + step_km;
        let min_km = current_km + min_leg;
        let max_km = total_km - min_leg;
        if min_km >= max_km {
            break;
        }

        let chosen = candidates
            .iter()
            .filter(|c| c.route_km >= min_km && c.route_km <= max_km)
            .filter(|c| c.name_norm != current_name_norm)
            .filter(|c| !(c.name_norm == end_name_norm && (total_km - c.route_km) < step_km * 0.85))
            .min_by(|a, b| {
                let sa =
                    (a.route_km - target_km).abs() + a.kind.step_penalty_km() + a.detour_km * 0.45;
                let sb =
                    (b.route_km - target_km).abs() + b.kind.step_penalty_km() + b.detour_km * 0.45;
                sa.total_cmp(&sb)
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.detour_km.total_cmp(&b.detour_km))
                    .then_with(|| a.route_km.total_cmp(&b.route_km))
            });

        if let Some(place) = chosen {
            current_km = place.route_km;
            current_name_norm = place.name_norm.clone();
            stops.push(RoadbookStop {
                name: place.name.clone(),
                kind: Some(place.kind),
                route_km: place.route_km,
                detour_km: place.detour_km,
            });
        } else if candidates.is_empty() {
            let label = format!("km {}", target_km.round() as u32);
            current_km = target_km;
            current_name_norm = normalize_ascii_lower(&label);
            stops.push(RoadbookStop {
                name: label,
                kind: None,
                route_km: target_km,
                detour_km: 0.0,
            });
        } else {
            break;
        }
    }

    stops.push(end_stop);
    stops
}

pub fn format_step_label(step_km: f64) -> String {
    if (step_km - step_km.round()).abs() < 1e-6 {
        format!("{} km", step_km.round() as i32)
    } else {
        format!("{step_km:.1} km")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AbbrevContext {
    Place,
    Campsite,
    Address,
}

pub fn abbreviate_place(text: &str) -> String {
    abbreviate_text(text, AbbrevContext::Place)
}

pub fn abbreviate_campsite_name(text: &str) -> String {
    abbreviate_text(text, AbbrevContext::Campsite)
}

pub fn abbreviate_address(text: &str) -> String {
    abbreviate_text(text, AbbrevContext::Address)
}

pub fn compact_opening(raw: &str) -> String {
    raw.replace(" – ", "–")
        .replace(" - ", "–")
        .replace("Year-round", "Toute l'année")
}

#[derive(Clone, Debug)]
struct TextToken {
    text: String,
    is_word: bool,
}

fn tokenize_text(input: &str) -> Vec<TextToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_is_word: Option<bool> = None;

    for ch in input.chars() {
        let is_word = ch.is_alphabetic();
        if current_is_word == Some(is_word) {
            current.push(ch);
        } else {
            if let Some(prev_word) = current_is_word {
                tokens.push(TextToken {
                    text: std::mem::take(&mut current),
                    is_word: prev_word,
                });
            }
            current.push(ch);
            current_is_word = Some(is_word);
        }
    }
    if let Some(prev_word) = current_is_word {
        tokens.push(TextToken {
            text: current,
            is_word: prev_word,
        });
    }
    tokens
}

fn match_case(original: &str, lower_abbrev: &str, capitalize_first: bool) -> String {
    let starts_upper = original.chars().next().is_some_and(char::is_uppercase);
    if !capitalize_first || !starts_upper {
        return lower_abbrev.to_owned();
    }
    let mut chars = lower_abbrev.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(lower_abbrev.len());
    for c in first.to_uppercase() {
        out.push(c);
    }
    out.push_str(chars.as_str());
    out
}

fn abbreviate_text(input: &str, ctx: AbbrevContext) -> String {
    let tokens = tokenize_text(input.trim());
    let word_count = tokens.iter().filter(|t| t.is_word).count();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.is_word {
            out.push_str(&tok.text);
            i += 1;
            continue;
        }

        let norm = normalize_ascii_lower(&tok.text);
        let at_start = i == 0;
        let has_prev_word = i >= 2 && tokens[i - 2].is_word;
        let prev_sep = (i >= 1).then(|| tokens[i - 1].text.as_str());
        let next_sep = tokens.get(i + 1).map(|t| t.text.as_str());
        let next_word_norm = tokens
            .get(i + 2)
            .filter(|t| t.is_word)
            .map(|t| normalize_ascii_lower(&t.text));
        let has_next_word = next_word_norm.is_some();

        // Multi-word sequences first.
        if norm == "notre"
            && matches!(next_sep, Some("-" | " "))
            && next_word_norm.as_deref() == Some("dame")
        {
            out.push_str("N.-D.");
            i += 3;
            continue;
        }
        if ctx == AbbrevContext::Address {
            if norm == "route" && matches!(next_sep, Some(" ")) {
                match next_word_norm.as_deref() {
                    Some("departementale") => {
                        out.push_str("RD");
                        i += 3;
                        continue;
                    }
                    Some("nationale") => {
                        out.push_str("RN");
                        i += 3;
                        continue;
                    }
                    _ => {}
                }
            }
            if norm == "rond"
                && matches!(next_sep, Some("-" | " "))
                && next_word_norm.as_deref() == Some("point")
            {
                out.push_str(&match_case(&tok.text, "rd-pt", at_start));
                i += 3;
                continue;
            }
            if norm == "lieu"
                && matches!(next_sep, Some("-" | " "))
                && next_word_norm.as_deref() == Some("dit")
            {
                out.push_str(&match_case(&tok.text, "l.-d.", at_start));
                i += 3;
                continue;
            }
            if norm == "zone" && matches!(next_sep, Some(" ")) {
                match next_word_norm.as_deref() {
                    Some("industrielle") => {
                        out.push_str("ZI");
                        i += 3;
                        continue;
                    }
                    Some("artisanale") => {
                        out.push_str("ZA");
                        i += 3;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        if ctx == AbbrevContext::Campsite
            && norm == "aire"
            && matches!(next_sep, Some(" "))
            && next_word_norm.as_deref() == Some("naturelle")
            && word_count > 2
        {
            out.push_str("Aire nat.");
            i += 3;
            continue;
        }

        // `-sur-` in French compound commune names -> `-s/` (e.g. Chaumont-sur-Loire -> Chaumont-s/Loire).
        if norm == "sur"
            && has_prev_word
            && prev_sep == Some("-")
            && next_sep == Some("-")
            && has_next_word
        {
            out.push_str("s/");
            i += 2; // consume `sur` and trailing `-`
            continue;
        }

        // Saint / Sainte / Saints / Saintes when part of a compound name.
        let compound_saint = has_next_word || prev_sep == Some("-");
        if compound_saint {
            let saint_abbrev = match norm.as_str() {
                "saint" => Some("st"),
                "sainte" => Some("ste"),
                "saints" => Some("sts"),
                "saintes" if has_next_word => Some("stes"),
                _ => None,
            };
            if let Some(ab) = saint_abbrev {
                out.push_str(&match_case(&tok.text, ab, true));
                i += 1;
                continue;
            }
        }

        // Titles common in French street & place names.
        let title_abbrev = match norm.as_str() {
            "general" if has_next_word => Some("gén."),
            "marechal" if has_next_word => Some("mal"),
            "president" if has_next_word => Some("prés."),
            "docteur" if has_next_word => Some("dr"),
            "professeur" if has_next_word => Some("pr"),
            "commandant" if has_next_word => Some("cdt"),
            "capitaine" if has_next_word => Some("cne"),
            "colonel" if has_next_word => Some("col."),
            "lieutenant" if has_next_word => Some("lt"),
            "monseigneur" if has_next_word => Some("mgr"),
            _ => None,
        };
        if let Some(ab) = title_abbrev {
            out.push_str(&match_case(&tok.text, ab, true));
            i += 1;
            continue;
        }

        // Campsite-specific abbreviations (when part of a multi-word name).
        if ctx == AbbrevContext::Campsite && word_count > 1 {
            let camp_abbrev = match norm.as_str() {
                "camping" => Some("camp."),
                "municipal" | "municipale" => Some("mun."),
                "international" | "internationale" => Some("int."),
                "caravaning" => Some("carav."),
                "residentiel" | "residentielle" => Some("rés."),
                _ => None,
            };
            if let Some(ab) = camp_abbrev {
                out.push_str(&match_case(&tok.text, ab, true));
                i += 1;
                continue;
            }
        }

        // Street / address abbreviations.
        if ctx == AbbrevContext::Address {
            let road_abbrev = match norm.as_str() {
                "avenue" => Some("av."),
                "boulevard" => Some("bd"),
                "route" => Some("rte"),
                "chemin" => Some("ch."),
                "impasse" => Some("imp."),
                "place" if has_next_word => Some("pl."),
                "allee" | "allees" => Some("all."),
                "passage" if has_next_word => Some("pass."),
                "square" if has_next_word => Some("sq."),
                "promenade" if has_next_word => Some("prom."),
                "esplanade" if has_next_word => Some("espl."),
                "faubourg" if has_next_word => Some("fg"),
                "lotissement" => Some("lot."),
                "residence" if has_next_word => Some("rés."),
                "domaine" if has_next_word => Some("dom."),
                "hameau" if has_next_word => Some("ham."),
                "carrefour" if has_next_word => Some("carr."),
                "traverse" if has_next_word => Some("trav."),
                "sentier" if has_next_word => Some("sent."),
                "departementale" => Some("dép."),
                "nationale" if has_next_word => Some("nat."),
                _ => None,
            };
            if let Some(ab) = road_abbrev {
                out.push_str(&match_case(&tok.text, ab, at_start));
                i += 1;
                continue;
            }
        }

        out.push_str(&tok.text);
        i += 1;
    }

    out
}

pub fn suggested_filename(track: &GpxTrack, extension: &str) -> String {
    let stem = track
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&track.name);
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let clean = safe.trim_matches('-');
    let base = if clean.is_empty() { "itinerary" } else { clean };
    format!("{base}-roadbook.{extension}")
}

pub fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::from("file://");
    if !raw.starts_with('/') {
        out.push('/');
    }
    for byte in raw.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(*byte as char);
            }
            b => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

pub fn to_markdown(roadbook: &Roadbook) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Roadbook — {}", roadbook.title);
    let _ = writeln!(
        out,
        "\nTotal: {:.1} km · Step: ~{} · Corridor: ±{:.1} km · {} stages · {} campsites ({} with phone)\n",
        roadbook.total_km,
        format_step_label(roadbook.step_km),
        roadbook.corridor_km,
        roadbook.legs.len(),
        roadbook.total_campsites,
        roadbook.campsites_with_phone,
    );

    for leg in &roadbook.legs {
        let _ = writeln!(
            out,
            "{}. **{} → {} → {:.1} km** *(km {:.1})*",
            leg.index,
            abbreviate_place(&leg.from.name),
            abbreviate_place(&leg.to.name),
            leg.distance_km,
            leg.cumulative_km
        );
        for m in &leg.campsites {
            let c = &m.campsite;
            let mut parts = vec![format!(
                "km {:.1} (+{:.1} km {})",
                m.route_km,
                m.detour_km,
                m.side.short()
            )];
            if let Some(stars) = c.stars {
                parts.push("★".repeat(usize::from(stars)));
            }
            if c.municipal {
                parts.push("Mun.".into());
            }
            if let Some(phone) = &c.phone {
                parts.push(format!("Tél: {phone}"));
            }
            if let Some(open) = c.opening_summary() {
                parts.push(compact_opening(&open));
            }
            if let Some(addr) = c.full_address() {
                parts.push(abbreviate_address(&addr));
            }
            let _ = writeln!(
                out,
                "   - ⛺ **{}** — {}",
                abbreviate_campsite_name(&c.name),
                parts.join(" · ")
            );
        }
    }
    out
}

pub fn to_printable_html(roadbook: &Roadbook, auto_print: bool) -> String {
    let mut out = String::with_capacity(8192);
    let title = escape_html(&roadbook.title);
    let step_label = format_step_label(roadbook.step_km);
    let scale = roadbook.font_scale();
    let header_scale = scale.min(1.5);
    let _ = write!(
        out,
        r#"<!DOCTYPE html>
<html lang="fr">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Roadbook — {title}</title>
<style>
  @page {{ size: A4 portrait; margin: 13mm 14mm; }}
  :root {{ --s: {scale:.2}; --hs: {header_scale:.2}; }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    background: #eef1f5;
    color: #18181b;
    font-family: ui-sans-serif, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
    font-size: calc(13px * var(--s));
    line-height: 1.4;
    -webkit-print-color-adjust: exact;
    print-color-adjust: exact;
  }}
  .toolbar {{
    position: sticky;
    top: 0;
    z-index: 10;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 20px;
    background: #18181b;
    color: #fafafa;
    font-size: 13px;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.18);
  }}
  .toolbar-btn {{
    border: 0;
    border-radius: 6px;
    background: #2563eb;
    color: #ffffff;
    font-weight: 600;
    font-size: 13px;
    padding: 7px 14px;
    cursor: pointer;
  }}
  .toolbar-btn:hover {{ background: #1d4ed8; }}
  .sheet {{
    max-width: 210mm;
    min-height: 297mm;
    margin: 22px auto;
    padding: 15mm 16mm;
    background: #ffffff;
    border-radius: 4px;
    box-shadow: 0 6px 24px rgba(15, 23, 42, 0.12);
  }}
  header {{
    border-bottom: 2px solid #1d4ed8;
    padding-bottom: calc(10px * var(--hs));
    margin-bottom: calc(14px * var(--hs));
  }}
  .kicker {{
    display: flex;
    justify-content: space-between;
    font-size: calc(10px * var(--hs));
    font-weight: 700;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: #1d4ed8;
    margin-bottom: 4px;
  }}
  h1 {{
    margin: 0 0 6px 0;
    font-size: calc(20px * var(--hs));
    line-height: 1.2;
    color: #09090b;
  }}
  .meta {{
    font-size: calc(12px * var(--hs));
    color: #52525b;
  }}
  .stage {{
    break-inside: avoid;
    page-break-inside: avoid;
    border-bottom: 1px solid #e4e4e7;
    padding: calc(8px * var(--s)) 0;
  }}
  .stage-row {{
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }}
  .stage-main {{
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: calc(7px * var(--s));
    flex: 1;
    min-width: 0;
  }}
  .stage-num {{
    display: inline-block;
    min-width: calc(22px * var(--s));
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: calc(11px * var(--s));
    font-weight: 600;
    color: #71717a;
  }}
  .place {{
    font-weight: 700;
    font-size: calc(13.5px * var(--s));
    color: #18181b;
    overflow-wrap: anywhere;
  }}
  .arrow {{
    color: #1d4ed8;
    font-weight: 700;
  }}
  .leg-km {{
    display: inline-block;
    padding: calc(1px * var(--s)) calc(7px * var(--s));
    border-radius: 4px;
    background: #eff6ff;
    border: 1px solid #bfdbfe;
    color: #1e40af;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-weight: 700;
    font-size: calc(12px * var(--s));
    white-space: nowrap;
  }}
  .cumul {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: calc(11px * var(--s));
    color: #71717a;
    white-space: nowrap;
  }}
  .campsites {{
    margin: calc(6px * var(--s)) 0 calc(2px * var(--s)) calc(22px * var(--hs));
    display: flex;
    flex-direction: column;
    gap: calc(5px * var(--s));
    min-width: 0;
  }}
  .camp {{
    border-left: calc(3px * var(--hs)) solid #15803d;
    background: #f4faf6;
    border-radius: 0 4px 4px 0;
    padding: calc(5px * var(--s)) calc(9px * var(--hs));
    min-width: 0;
    overflow-wrap: anywhere;
  }}
  .camp-head {{
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: calc(4px * var(--s)) 8px;
    min-width: 0;
  }}
  .camp-title {{
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: calc(5px * var(--s));
    font-weight: 600;
    color: #09090b;
    font-size: calc(12.5px * var(--s));
    min-width: 0;
    overflow-wrap: anywhere;
  }}
  .camp-icon {{
    width: calc(13px * var(--s));
    height: calc(13px * var(--s));
    color: #15803d;
    flex-shrink: 0;
  }}
  .stars {{ color: #b45309; font-size: calc(11px * var(--s)); }}
  .badge {{
    font-size: calc(10px * var(--s));
    font-weight: 600;
    padding: 0 calc(5px * var(--s));
    border-radius: 3px;
    background: #e0f2fe;
    color: #0369a1;
  }}
  .camp-pos {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: calc(11px * var(--s));
    color: #52525b;
    white-space: nowrap;
  }}
  .camp-details {{
    margin-top: calc(2px * var(--s));
    font-size: calc(11.5px * var(--s));
    color: #3f3f46;
    display: flex;
    flex-wrap: wrap;
    gap: calc(3px * var(--s)) calc(10px * var(--hs));
    min-width: 0;
    overflow-wrap: anywhere;
  }}
  .phone {{
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-weight: 700;
    color: #15803d;
  }}
  .muted {{ color: #71717a; }}
  footer {{
    margin-top: 16px;
    padding-top: 8px;
    border-top: 1px solid #d4d4d8;
    display: flex;
    justify-content: space-between;
    font-size: 10.5px;
    color: #71717a;
  }}
  @media print {{
    body {{ background: #ffffff; }}
    .toolbar {{ display: none; }}
    .sheet {{
      max-width: none;
      min-height: 0;
      margin: 0;
      padding: 0;
      border-radius: 0;
      box-shadow: none;
    }}
  }}
</style>
</head>
<body>
<div class="toolbar">
  <span>Roadbook — {title} ({total_km:.1} km · {stages} stages · {camps} campsites · text {font_pct}%)</span>
  <button class="toolbar-btn" onclick="window.print()">Print / Save PDF</button>
</div>
<main class="sheet">
  <header>
    <div class="kicker">
      <span>Roadbook</span>
      <span>Step ~{step_label} · Corridor ±{corridor:.1} km</span>
    </div>
    <h1>{title}</h1>
    <div class="meta">{total_km:.1} km total · {stages} stages · {camps} campsites ({phones} with phone)</div>
  </header>
"#,
        total_km = roadbook.total_km,
        stages = roadbook.legs.len(),
        camps = roadbook.total_campsites,
        phones = roadbook.campsites_with_phone,
        corridor = roadbook.corridor_km,
        font_pct = roadbook.font_percent,
    );

    const TENT_SVG: &str = r#"<svg class="camp-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 21 14 3"/><path d="M20.5 21 10 3"/><path d="M15.5 21 12 15l-3.5 6"/><path d="M2 21h20"/></svg>"#;

    for leg in &roadbook.legs {
        let from_disp = abbreviate_place(&leg.from.name);
        let to_disp = abbreviate_place(&leg.to.name);
        let _ = writeln!(
            out,
            r#"  <section class="stage">
    <div class="stage-row">
      <span class="stage-num">{:02}</span>
      <div class="stage-main">
        <span class="place">{}</span>
        <span class="arrow">→</span>
        <span class="place">{}</span>
        <span class="arrow">→</span>
        <span class="leg-km">{:.1} km</span>
      </div>
      <span class="cumul">km {:.1}</span>
    </div>"#,
            leg.index,
            escape_html(&from_disp),
            escape_html(&to_disp),
            leg.distance_km,
            leg.cumulative_km,
        );

        if !leg.campsites.is_empty() {
            out.push_str("    <div class=\"campsites\">\n");
            for m in &leg.campsites {
                let c = &m.campsite;
                let camp_name = abbreviate_campsite_name(&c.name);
                let stars = c
                    .stars
                    .map(|n| {
                        format!(
                            r#"<span class="stars">{}</span>"#,
                            "★".repeat(usize::from(n))
                        )
                    })
                    .unwrap_or_default();
                let municipal = if c.municipal {
                    r#"<span class="badge">Mun.</span>"#
                } else {
                    ""
                };
                let _ = writeln!(
                    out,
                    r#"      <div class="camp">
        <div class="camp-head">
          <div class="camp-title">{TENT_SVG}<span>{}</span>{stars}{municipal}</div>
          <span class="camp-pos">km {:.1} · +{:.1} km {}</span>
        </div>
        <div class="camp-details">"#,
                    escape_html(&camp_name),
                    m.route_km,
                    m.detour_km,
                    m.side.short(),
                );
                match &c.phone {
                    Some(phone) => {
                        let _ = write!(
                            out,
                            r#"          <span class="phone">{}</span>"#,
                            escape_html(phone)
                        );
                    }
                    None => {
                        out.push_str(r#"          <span class="muted">Sans tél.</span>"#);
                    }
                }
                if let Some(open) = c.opening_summary() {
                    let _ = write!(out, "<span>{}</span>", escape_html(&compact_opening(&open)));
                }
                if let Some(addr) = c.full_address() {
                    let _ = write!(
                        out,
                        "<span>{}</span>",
                        escape_html(&abbreviate_address(&addr))
                    );
                }
                out.push_str("\n        </div>\n      </div>\n");
            }
            out.push_str("    </div>\n");
        }

        out.push_str("  </section>\n");
    }

    let _ = write!(
        out,
        r#"  <footer>
    <span>Total: {:.1} km · {} stages · {} campsites</span>
    <span>Vélo Camping · OpenStreetMap &amp; DATAtourisme</span>
  </footer>
</main>
"#,
        roadbook.total_km,
        roadbook.legs.len(),
        roadbook.total_campsites,
    );

    if auto_print {
        out.push_str("<script>window.addEventListener('load', () => window.print());</script>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Native pure-Rust A4 PDF 1.4 generator (zero external dependencies)
// ---------------------------------------------------------------------------

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 42.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN_X;
const TOP_Y: f32 = PAGE_H - 42.0;
const BOTTOM_Y: f32 = 48.0;

// Adobe Helvetica regular glyph widths (1/1000 em) for ASCII 0x20..=0x7E.
const HELVETICA_WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn measure_text(text: &str, font_size: f32, bold: bool) -> f32 {
    let mut sum = 0u32;
    for ch in text.chars() {
        let w: u16 = match ch {
            '–' | '€' | '«' | '»' => 556,
            '—' | '…' | 'Œ' => 1000,
            'œ' => 944,
            '·' | '•' => 278,
            '’' | '‘' => 222,
            '“' | '”' => 333,
            _ => {
                let base = match ch {
                    'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
                    'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
                    'ç' => 'c',
                    'Ç' => 'C',
                    'è' | 'é' | 'ê' | 'ë' => 'e',
                    'È' | 'É' | 'Ê' | 'Ë' => 'E',
                    'ì' | 'í' | 'î' | 'ï' => 'i',
                    'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
                    'ñ' => 'n',
                    'Ñ' => 'N',
                    'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
                    'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'O',
                    'ù' | 'ú' | 'û' | 'ü' => 'u',
                    'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
                    'ý' | 'ÿ' => 'y',
                    'Ÿ' => 'Y',
                    other => other,
                };
                if (0x20..=0x7E).contains(&(base as u32)) {
                    HELVETICA_WIDTHS[(base as u32 - 0x20) as usize]
                } else {
                    556
                }
            }
        };
        sum += u32::from(w);
    }
    let scale = if bold { 1.13 } else { 1.03 };
    (sum as f32 / 1000.0) * font_size * scale
}

fn pdf_escape_winansi(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + 8);
    let mut push_byte = |b: u8| match b {
        b'(' | b')' | b'\\' => {
            bytes.push(b'\\');
            bytes.push(b);
        }
        0x20..=0x7E => bytes.push(b),
        other => {
            let _ = std::io::Write::write_fmt(&mut bytes, format_args!("\\{other:03o}"));
        }
    };

    for ch in text.chars() {
        match ch {
            '\u{0020}'..='\u{007E}' | '\u{00A0}'..='\u{00FF}' => push_byte(ch as u8),
            '€' => push_byte(0x80),
            '…' => push_byte(0x85),
            'Š' => push_byte(0x8A),
            'Œ' => push_byte(0x8C),
            'Ž' => push_byte(0x8E),
            '‘' => push_byte(0x91),
            '’' => push_byte(0x92),
            '“' => push_byte(0x93),
            '”' => push_byte(0x94),
            '•' => push_byte(0x95),
            '–' => push_byte(0x96),
            '—' => push_byte(0x97),
            'š' => push_byte(0x9A),
            'œ' => push_byte(0x9C),
            'ž' => push_byte(0x9E),
            'Ÿ' => push_byte(0x9F),
            '→' => {
                push_byte(b'-');
                push_byte(b'>');
            }
            '★' => push_byte(b'*'),
            'ł' => push_byte(b'l'),
            'Ł' => push_byte(b'L'),
            other => {
                let folded = normalize_ascii_lower(&other.to_string());
                if folded.is_empty() {
                    push_byte(b'?');
                } else {
                    for b in folded.bytes() {
                        push_byte(if (0x20..=0x7E).contains(&b) { b } else { b'?' });
                    }
                }
            }
        }
    }
    bytes
}

fn wrap_text(text: &str, max_width: f32, font_size: f32, bold: bool) -> Vec<String> {
    let max_width = max_width.max(font_size * 2.0);
    if measure_text(text, font_size, bold) <= max_width {
        return vec![text.to_owned()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if measure_text(&candidate, font_size, bold) <= max_width {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if measure_text(word, font_size, bold) <= max_width {
            current.push_str(word);
        } else {
            // Break overlong hyphenated/slashed words cleanly, then by char if needed.
            let pieces = split_long_word(word, max_width, font_size, bold);
            let last_idx = pieces.len().saturating_sub(1);
            for (idx, piece) in pieces.into_iter().enumerate() {
                if idx < last_idx {
                    lines.push(piece);
                } else {
                    current = piece;
                }
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn split_long_word(word: &str, max_width: f32, font_size: f32, bold: bool) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0;
    for (idx, ch) in word.char_indices() {
        if matches!(ch, '-' | '/' | '–') {
            let end = idx + ch.len_utf8();
            chunks.push(&word[start..end]);
            start = end;
        }
    }
    if start < word.len() {
        chunks.push(&word[start..]);
    }

    let mut out = Vec::new();
    let mut current = String::new();
    for chunk in chunks {
        let candidate = format!("{current}{chunk}");
        if !current.is_empty() && measure_text(&candidate, font_size, bold) > max_width {
            out.push(std::mem::take(&mut current));
        }
        if measure_text(chunk, font_size, bold) <= max_width {
            current.push_str(chunk);
        } else {
            for ch in chunk.chars() {
                let mut next = current.clone();
                next.push(ch);
                if !current.is_empty() && measure_text(&next, font_size, bold) > max_width {
                    out.push(std::mem::take(&mut current));
                }
                current.push(ch);
            }
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn truncate_to_width(text: &str, max_width: f32, font_size: f32, bold: bool) -> String {
    if measure_text(text, font_size, bold) <= max_width {
        return text.to_owned();
    }
    let ellipsis = "…";
    let ell_w = measure_text(ellipsis, font_size, bold);
    let mut out = String::new();
    for ch in text.chars() {
        let mut next = out.clone();
        next.push(ch);
        if measure_text(&next, font_size, bold) + ell_w > max_width {
            break;
        }
        out = next;
    }
    out.push('…');
    out
}

struct PdfPage {
    stream: Vec<u8>,
}

impl PdfPage {
    fn new() -> Self {
        Self {
            stream: Vec::with_capacity(4096),
        }
    }

    fn text(&mut self, font: &str, size: f32, x: f32, y: f32, rgb: (f32, f32, f32), text: &str) {
        use std::io::Write as _;
        let _ = write!(
            self.stream,
            "BT {r:.3} {g:.3} {b:.3} rg /{font} {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm (",
            r = rgb.0,
            g = rgb.1,
            b = rgb.2,
        );
        self.stream.extend_from_slice(&pdf_escape_winansi(text));
        self.stream.extend_from_slice(b") Tj ET\n");
    }

    fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: (f32, f32, f32)) {
        use std::io::Write as _;
        let _ = writeln!(
            self.stream,
            "{:.3} {:.3} {:.3} rg {x:.2} {y:.2} {w:.2} {h:.2} re f",
            rgb.0, rgb.1, rgb.2
        );
    }

    fn rect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, lw: f32, rgb: (f32, f32, f32)) {
        use std::io::Write as _;
        let _ = writeln!(
            self.stream,
            "q {:.3} {:.3} {:.3} RG {lw:.2} w {x:.2} {y:.2} {w:.2} {h:.2} re S Q",
            rgb.0, rgb.1, rgb.2
        );
    }

    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, lw: f32, rgb: (f32, f32, f32)) {
        use std::io::Write as _;
        let _ = writeln!(
            self.stream,
            "q {:.3} {:.3} {:.3} RG {lw:.2} w {x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S Q",
            rgb.0, rgb.1, rgb.2
        );
    }

    fn arrow(&mut self, x: f32, baseline_y: f32, scale: f32, rgb: (f32, f32, f32)) {
        use std::io::Write as _;
        let cy = baseline_y + 3.4 * scale;
        let len = 9.0 * scale;
        let x2 = x + len;
        let head_x = x2 - 3.0 * scale;
        let head_y = 2.6 * scale;
        let lw = (1.1 * scale).clamp(0.85, 2.2);
        let _ = writeln!(
            self.stream,
            "q {:.3} {:.3} {:.3} RG {lw:.2} w 1 J 1 j {x:.2} {cy:.2} m {x2:.2} {cy:.2} l {head_x:.2} {:.2} m {x2:.2} {cy:.2} l {head_x:.2} {:.2} l S Q",
            rgb.0,
            rgb.1,
            rgb.2,
            cy + head_y,
            cy - head_y,
        );
    }

    fn tent_icon(&mut self, x: f32, baseline_y: f32, scale: f32, rgb: (f32, f32, f32)) {
        use std::io::Write as _;
        let y0 = baseline_y - 0.5 * scale;
        let top = y0 + 7.5 * scale;
        let lw = (0.95 * scale).clamp(0.75, 2.0);
        let _ = writeln!(
            self.stream,
            "q {:.3} {:.3} {:.3} RG {lw:.2} w 1 J 1 j {:.2} {y0:.2} m {:.2} {top:.2} l {:.2} {y0:.2} l {:.2} {y0:.2} m {:.2} {y0:.2} l {:.2} {y0:.2} m {:.2} {:.2} l {:.2} {y0:.2} l S Q",
            rgb.0,
            rgb.1,
            rgb.2,
            x + 0.8 * scale,
            x + 4.5 * scale,
            x + 8.2 * scale,
            x,
            x + 9.0 * scale,
            x + 3.2 * scale,
            x + 4.5 * scale,
            y0 + 3.0 * scale,
            x + 5.8 * scale,
        );
    }

    fn stars(
        &mut self,
        count: u8,
        mut x: f32,
        baseline_y: f32,
        scale: f32,
        rgb: (f32, f32, f32),
    ) -> f32 {
        use std::f32::consts::PI;
        use std::io::Write as _;
        let cy = baseline_y + 3.2 * scale;
        let outer = 3.2 * scale;
        let inner = 1.35 * scale;
        for _ in 0..count {
            let cx = x + outer;
            let _ = write!(self.stream, "q {:.3} {:.3} {:.3} rg ", rgb.0, rgb.1, rgb.2);
            for i in 0..10 {
                let angle = PI / 2.0 + (i as f32) * PI / 5.0;
                let r = if i % 2 == 0 { outer } else { inner };
                let px = cx + r * angle.cos();
                let py = cy + r * angle.sin();
                let op = if i == 0 { "m" } else { "l" };
                let _ = write!(self.stream, "{px:.2} {py:.2} {op} ");
            }
            self.stream.extend_from_slice(b"h f Q\n");
            x += outer * 2.0 + 1.4 * scale;
        }
        x
    }
}

struct StagePdfLayout {
    num_indent: f32,
    height: f32,
    line_step: f32,
    wrap_after_from: bool,
    wrap_pill: bool,
    from_label: String,
    to_label: String,
    dist_str: String,
    pill_w: f32,
    cumul_str: String,
    cumul_w: f32,
}

fn plan_stage_layout(leg: &RoadbookLeg, s: f32) -> StagePdfLayout {
    let hs = s.min(1.4);
    let num_size = 9.0 * hs;
    let place_size = 10.5 * s;
    let dist_size = 9.5 * s;
    let cumul_size = 8.5 * hs;
    let num_indent =
        (measure_text(&format!("{:02}", leg.index), num_size, true) + 6.0 * hs).max(18.0 * hs);
    let arrow_span = 9.0 * s + 12.0 * hs;
    let dist_str = format!("{:.1} km", leg.distance_km);
    let pill_w = measure_text(&dist_str, dist_size, true) + 10.0 * hs;
    let cumul_str = format!("km {:.1}", leg.cumulative_km);
    let cumul_w = measure_text(&cumul_str, cumul_size, false);
    let line_step = 15.5 * s;

    let from_disp = abbreviate_place(&leg.from.name);
    let to_disp = abbreviate_place(&leg.to.name);

    let first_line_w = (CONTENT_W - num_indent - cumul_w - 10.0).max(120.0);
    let full_line_w = (CONTENT_W - num_indent).max(120.0);
    let from_w = measure_text(&from_disp, place_size, true);
    let to_w = measure_text(&to_disp, place_size, true);

    if from_w + arrow_span + to_w + arrow_span + pill_w <= first_line_w {
        StagePdfLayout {
            num_indent,
            height: 22.0 * s,
            line_step,
            wrap_after_from: false,
            wrap_pill: false,
            from_label: from_disp,
            to_label: to_disp,
            dist_str,
            pill_w,
            cumul_str,
            cumul_w,
        }
    } else {
        let from_label = truncate_to_width(
            &from_disp,
            (first_line_w - arrow_span).max(60.0),
            place_size,
            true,
        );
        if to_w + arrow_span + pill_w <= full_line_w {
            StagePdfLayout {
                num_indent,
                height: 22.0 * s + line_step,
                line_step,
                wrap_after_from: true,
                wrap_pill: false,
                from_label,
                to_label: to_disp,
                dist_str,
                pill_w,
                cumul_str,
                cumul_w,
            }
        } else {
            let to_label = truncate_to_width(
                &to_disp,
                (full_line_w - arrow_span).max(60.0),
                place_size,
                true,
            );
            StagePdfLayout {
                num_indent,
                height: 22.0 * s + 2.0 * line_step,
                line_step,
                wrap_after_from: true,
                wrap_pill: true,
                from_label,
                to_label,
                dist_str,
                pill_w,
                cumul_str,
                cumul_w,
            }
        }
    }
}

pub fn to_pdf(roadbook: &Roadbook) -> Vec<u8> {
    const INK: (f32, f32, f32) = (0.09, 0.09, 0.11);
    const MUTED: (f32, f32, f32) = (0.38, 0.39, 0.43);
    const ACCENT: (f32, f32, f32) = (0.11, 0.31, 0.85);
    const PILL_BG: (f32, f32, f32) = (0.94, 0.96, 1.00);
    const PILL_BORDER: (f32, f32, f32) = (0.75, 0.86, 0.99);
    const DIVIDER: (f32, f32, f32) = (0.87, 0.87, 0.89);
    const CAMP_BG: (f32, f32, f32) = (0.95, 0.98, 0.96);
    const GREEN: (f32, f32, f32) = (0.08, 0.50, 0.24);
    const AMBER: (f32, f32, f32) = (0.72, 0.36, 0.04);

    let s = roadbook.font_scale();
    let hs = s.min(1.4);
    let num_size = 9.0 * hs;
    let place_size = 10.5 * s;
    let dist_size = 9.5 * s;
    let cumul_size = 8.5 * hs;
    let arrow_gap = 6.0 * hs;
    let arrow_advance = 9.0 * s + arrow_gap;
    let pill_h = 14.5 * s;
    let camp_gap = 4.0 * hs;

    let mut pages: Vec<PdfPage> = Vec::new();
    let mut page = PdfPage::new();
    let mut cursor_y = draw_first_page_header(&mut page, roadbook, s, INK, MUTED, ACCENT);
    let mut page_has_content = false;

    for leg in &roadbook.legs {
        let stage = plan_stage_layout(leg, s);
        let camp_layouts: Vec<CampsiteCardLayout> = leg
            .campsites
            .iter()
            .map(|m| campsite_card_layout(m, stage.num_indent, s))
            .collect();
        let camps_total_h: f32 = camp_layouts.iter().map(|c| c.height + camp_gap).sum();
        let block_h = stage.height
            + if camps_total_h > 0.0 {
                camps_total_h + 6.0 * hs
            } else {
                4.0 * hs
            };

        let whole_block_needs_break =
            cursor_y - block_h < BOTTOM_Y && block_h <= TOP_Y - 36.0 - BOTTOM_Y;
        let header_needs_break = cursor_y - stage.height - 8.0 < BOTTOM_Y;
        if page_has_content && (whole_block_needs_break || header_needs_break) {
            pages.push(page);
            page = PdfPage::new();
            cursor_y = draw_continuation_header(&mut page, roadbook, MUTED, ACCENT, DIVIDER);
        }

        // Draw stage row: 01  A → B → 8.2 km   (km 8.2)
        let baseline = cursor_y - 13.0 * s;
        let num_str = format!("{:02}", leg.index);
        page.text("F2", num_size, MARGIN_X, baseline, MUTED, &num_str);

        page.text(
            "F1",
            cumul_size,
            MARGIN_X + CONTENT_W - stage.cumul_w,
            baseline,
            MUTED,
            &stage.cumul_str,
        );

        let start_x = MARGIN_X + stage.num_indent;
        let mut x = start_x;
        let mut y = baseline;

        page.text("F2", place_size, x, y, INK, &stage.from_label);
        x += measure_text(&stage.from_label, place_size, true) + arrow_gap;
        page.arrow(x, y, s, ACCENT);

        if stage.wrap_after_from {
            x = start_x;
            y -= stage.line_step;
        } else {
            x += arrow_advance;
        }

        page.text("F2", place_size, x, y, INK, &stage.to_label);
        x += measure_text(&stage.to_label, place_size, true) + arrow_gap;
        page.arrow(x, y, s, ACCENT);

        if stage.wrap_pill {
            x = start_x;
            y -= stage.line_step;
        } else {
            x += arrow_advance;
        }

        page.rect_fill(x, y - 3.0 * s, stage.pill_w, pill_h, PILL_BG);
        page.rect_stroke(x, y - 3.0 * s, stage.pill_w, pill_h, 0.65, PILL_BORDER);
        page.text("F2", dist_size, x + 5.0 * hs, y, ACCENT, &stage.dist_str);

        cursor_y -= stage.height;
        page_has_content = true;

        // Draw interleaved campsites for this leg
        let card_indent = stage.num_indent.min(26.0);
        let card_x = MARGIN_X + card_indent;
        let card_w = CONTENT_W - card_indent;
        let tent_x = card_x + 6.5 * hs;
        let content_x = tent_x + 9.0 * hs + 5.0 * hs;
        let name_size = 9.5 * s;
        let pos_size = 8.0 * s;
        let muni_size = 8.0 * s;
        let detail_size = 8.5 * s;
        let name_step = 12.2 * s;
        let detail_step = 11.2 * s;

        for (m, layout) in leg.campsites.iter().zip(camp_layouts.iter()) {
            if cursor_y - layout.height - camp_gap < BOTTOM_Y {
                pages.push(page);
                page = PdfPage::new();
                cursor_y = draw_continuation_header(&mut page, roadbook, MUTED, ACCENT, DIVIDER);
            }
            let card_bottom = cursor_y - layout.height;
            page.rect_fill(card_x, card_bottom, card_w, layout.height, CAMP_BG);
            page.rect_fill(
                card_x,
                card_bottom,
                (2.5 * hs).clamp(2.0, 3.8),
                layout.height,
                GREEN,
            );

            let mut cur_y = cursor_y - 12.0 * s;
            page.tent_icon(tent_x, cur_y, hs, GREEN);

            if layout.meta_on_separate_line {
                for line in &layout.name_lines {
                    page.text("F2", name_size, content_x, cur_y, INK, line);
                    cur_y -= name_step;
                }
                let mut mx = content_x;
                if let Some(stars) = m.campsite.stars {
                    mx = page.stars(stars, mx, cur_y, s.min(1.8), AMBER) + 5.0 * hs;
                }
                if m.campsite.municipal {
                    page.text("F3", muni_size, mx, cur_y, ACCENT, "Mun.");
                }
                if layout.pos_on_own_line {
                    cur_y -= detail_step;
                    for line in &layout.pos_lines {
                        page.text("F1", pos_size, content_x, cur_y, MUTED, line);
                        cur_y -= detail_step;
                    }
                    cur_y -= 1.0 * hs;
                } else {
                    page.text(
                        "F1",
                        pos_size,
                        card_x + card_w - layout.pos_w - 6.0 * hs,
                        cur_y,
                        MUTED,
                        &layout.pos_str,
                    );
                    cur_y -= detail_step + 1.5 * hs;
                }
            } else {
                page.text(
                    "F1",
                    pos_size,
                    card_x + card_w - layout.pos_w - 6.0 * hs,
                    cur_y,
                    MUTED,
                    &layout.pos_str,
                );
                let first_name = layout.name_lines.first().map(String::as_str).unwrap_or("");
                let mut cx = content_x;
                page.text("F2", name_size, cx, cur_y, INK, first_name);
                cx += measure_text(first_name, name_size, true) + 6.5 * hs;
                if let Some(stars) = m.campsite.stars {
                    cx = page.stars(stars, cx, cur_y, s.min(1.8), AMBER) + 5.0 * hs;
                }
                if m.campsite.municipal {
                    page.text("F3", muni_size, cx, cur_y, ACCENT, "Mun.");
                }
                cur_y -= name_step;
            }

            if let Some((phone_lines, inline_rest)) = &layout.phone_block {
                for (p_idx, p_line) in phone_lines.iter().enumerate() {
                    page.text("F2", detail_size, content_x, cur_y, GREEN, p_line);
                    if p_idx == 0 && !inline_rest.is_empty() {
                        let pw = measure_text(p_line, detail_size, true);
                        page.text(
                            "F1",
                            detail_size,
                            content_x + pw + 5.0 * hs,
                            cur_y,
                            MUTED,
                            inline_rest,
                        );
                    }
                    cur_y -= detail_step;
                }
            }
            for line in &layout.extra_lines {
                page.text("F1", detail_size, content_x, cur_y, MUTED, line);
                cur_y -= detail_step;
            }

            cursor_y = card_bottom - camp_gap;
        }

        cursor_y -= 2.0 * hs;
        page.line(
            MARGIN_X,
            cursor_y,
            MARGIN_X + CONTENT_W,
            cursor_y,
            0.5,
            DIVIDER,
        );
        cursor_y -= 2.0 * hs;
    }

    pages.push(page);
    let total_pages = pages.len();
    for (idx, p) in pages.iter_mut().enumerate() {
        p.line(MARGIN_X, 36.0, MARGIN_X + CONTENT_W, 36.0, 0.5, DIVIDER);
        let left_footer = format!(
            "Total: {:.1} km · {} stages · {} campsites  |  OpenStreetMap & DATAtourisme",
            roadbook.total_km,
            roadbook.legs.len(),
            roadbook.total_campsites
        );
        p.text("F1", 7.8, MARGIN_X, 24.0, MUTED, &left_footer);
        let right_footer = format!("Page {} / {total_pages}", idx + 1);
        let rw = measure_text(&right_footer, 7.8, false);
        p.text(
            "F1",
            7.8,
            MARGIN_X + CONTENT_W - rw,
            24.0,
            MUTED,
            &right_footer,
        );
    }

    assemble_pdf_document(&pages)
}

struct CampsiteCardLayout {
    height: f32,
    name_lines: Vec<String>,
    meta_on_separate_line: bool,
    pos_on_own_line: bool,
    pos_str: String,
    pos_lines: Vec<String>,
    pos_w: f32,
    phone_block: Option<(Vec<String>, String)>,
    extra_lines: Vec<String>,
}

fn campsite_card_layout(m: &MatchedCampsite, num_indent: f32, s: f32) -> CampsiteCardLayout {
    let c = &m.campsite;
    let hs = s.min(1.4);
    let card_indent = num_indent.min(26.0);
    let card_w = CONTENT_W - card_indent;
    let inner_w = (card_w - (6.5 + 9.0 + 5.0 + 7.5) * hs).max(120.0);
    let name_size = 9.5 * s;
    let pos_size = 8.0 * s;
    let muni_size = 8.0 * s;
    let detail_size = 8.5 * s;

    let camp_name = abbreviate_campsite_name(&c.name);
    let pos_str = format!(
        "km {:.1} · +{:.1} km {}",
        m.route_km,
        m.detour_km,
        m.side.short()
    );
    let pos_w = measure_text(&pos_str, pos_size, false);
    let star_scale = s.min(1.8);
    let stars_w = c
        .stars
        .map(|n| f32::from(n) * (7.8 * star_scale) + 5.0 * hs)
        .unwrap_or(0.0);
    let muni_w = if c.municipal {
        measure_text("Mun.", muni_size, false) + 6.0 * hs
    } else {
        0.0
    };
    let name_full_w = measure_text(&camp_name, name_size, true);
    let inline_head_w = name_full_w + 6.5 * hs + stars_w + muni_w + 10.0 * hs + pos_w;

    let (name_lines, meta_on_separate_line) = if inline_head_w <= inner_w {
        (vec![camp_name], false)
    } else {
        (wrap_text(&camp_name, inner_w, name_size, true), true)
    };
    let has_badges = c.stars.is_some() || c.municipal;
    let pos_on_own_line = meta_on_separate_line
        && (pos_w > inner_w || (has_badges && stars_w + muni_w + pos_w + 6.0 * hs > inner_w));
    let pos_lines = if pos_on_own_line {
        wrap_text(&pos_str, inner_w, pos_size, false)
    } else {
        vec![pos_str.clone()]
    };

    let mut rest_parts = Vec::new();
    if let Some(open) = c.opening_summary() {
        rest_parts.push(compact_opening(&open));
    }
    if let Some(addr) = c.full_address() {
        rest_parts.push(abbreviate_address(&addr));
    }
    let rest_joined = rest_parts.join(" · ");

    let (phone_block, extra_lines) = match &c.phone {
        Some(phone) => {
            let phone_lines = wrap_text(phone, inner_w, detail_size, true);
            if rest_joined.is_empty() {
                (Some((phone_lines, String::new())), Vec::new())
            } else {
                let inline_candidate = format!("· {rest_joined}");
                let fits_inline = phone_lines.len() == 1
                    && measure_text(&phone_lines[0], detail_size, true)
                        + 5.0 * hs
                        + measure_text(&inline_candidate, detail_size, false)
                        <= inner_w;
                if fits_inline {
                    (Some((phone_lines, inline_candidate)), Vec::new())
                } else {
                    (
                        Some((phone_lines, String::new())),
                        wrap_text(&rest_joined, inner_w, detail_size, false),
                    )
                }
            }
        }
        None => {
            let combined = if rest_joined.is_empty() {
                "Sans tél.".to_owned()
            } else {
                format!("Sans tél. · {rest_joined}")
            };
            (None, wrap_text(&combined, inner_w, detail_size, false))
        }
    };

    let phone_line_count = phone_block.as_ref().map_or(0, |(lines, _)| lines.len());
    let detail_lines = phone_line_count + extra_lines.len();
    let meta_h = if meta_on_separate_line {
        if pos_on_own_line {
            11.2 * s * (1 + pos_lines.len()) as f32 + 1.0 * hs
        } else {
            11.2 * s + 1.5 * hs
        }
    } else {
        0.0
    };
    let height = 3.5 * s
        + (name_lines.len() as f32) * (12.2 * s)
        + meta_h
        + (detail_lines as f32) * (11.2 * s)
        + 4.5 * hs;

    CampsiteCardLayout {
        height,
        name_lines,
        meta_on_separate_line,
        pos_on_own_line,
        pos_str,
        pos_lines,
        pos_w,
        phone_block,
        extra_lines,
    }
}

fn draw_first_page_header(
    page: &mut PdfPage,
    roadbook: &Roadbook,
    scale: f32,
    ink: (f32, f32, f32),
    muted: (f32, f32, f32),
    accent: (f32, f32, f32),
) -> f32 {
    let hs = scale.min(1.45);
    let mut y = TOP_Y;
    page.text("F2", 8.5 * hs, MARGIN_X, y, accent, "ROADBOOK");
    let right_meta = format!(
        "STEP ~{}  ·  CORRIDOR ±{:.1} KM",
        format_step_label(roadbook.step_km).to_uppercase(),
        roadbook.corridor_km
    );
    let rw = measure_text(&right_meta, 8.0 * hs, true);
    page.text(
        "F2",
        8.0 * hs,
        MARGIN_X + CONTENT_W - rw,
        y,
        accent,
        &right_meta,
    );
    y -= 21.0 * hs;

    let title = truncate_to_width(&roadbook.title, CONTENT_W, 16.0 * hs, true);
    page.text("F2", 16.0 * hs, MARGIN_X, y, ink, &title);
    y -= 15.0 * hs;

    let summary = format!(
        "{:.1} km total · {} stages · {} campsites ({} with phone)",
        roadbook.total_km,
        roadbook.legs.len(),
        roadbook.total_campsites,
        roadbook.campsites_with_phone
    );
    page.text("F1", 9.0 * hs, MARGIN_X, y, muted, &summary);
    y -= 8.0 * hs;
    page.line(MARGIN_X, y, MARGIN_X + CONTENT_W, y, 1.5, accent);
    y - 6.0 * hs
}

fn draw_continuation_header(
    page: &mut PdfPage,
    roadbook: &Roadbook,
    muted: (f32, f32, f32),
    accent: (f32, f32, f32),
    divider: (f32, f32, f32),
) -> f32 {
    let y = TOP_Y;
    let label = truncate_to_width(
        &format!("ROADBOOK — {}", roadbook.title),
        CONTENT_W - 80.0,
        8.5,
        true,
    );
    page.text("F2", 8.5, MARGIN_X, y, accent, &label);
    let total = format!("{:.1} km", roadbook.total_km);
    let tw = measure_text(&total, 8.5, false);
    page.text("F1", 8.5, MARGIN_X + CONTENT_W - tw, y, muted, &total);
    page.line(
        MARGIN_X,
        y - 6.0,
        MARGIN_X + CONTENT_W,
        y - 6.0,
        0.75,
        divider,
    );
    y - 12.0
}

fn assemble_pdf_document(pages: &[PdfPage]) -> Vec<u8> {
    use std::io::Write as _;

    let mut pdf = Vec::with_capacity(16_384);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let page_count = pages.len();
    let total_objects = 5 + page_count * 2;
    let mut offsets: Vec<usize> = Vec::with_capacity(total_objects + 1);
    offsets.push(0);

    let mut write_obj = |pdf: &mut Vec<u8>, id: usize, body: &[u8]| {
        offsets.push(pdf.len());
        let _ = writeln!(pdf, "{id} 0 obj");
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    // 1: Catalog
    write_obj(&mut pdf, 1, b"<< /Type /Catalog /Pages 2 0 R >>");

    // 2: Pages
    let mut kids = String::new();
    for i in 0..page_count {
        let page_obj_id = 6 + i * 2;
        if i > 0 {
            kids.push(' ');
        }
        let _ = write!(kids, "{page_obj_id} 0 R");
    }
    let pages_dict = format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>");
    write_obj(&mut pdf, 2, pages_dict.as_bytes());

    // 3..5: Standard Type1 Fonts with WinAnsiEncoding
    write_obj(
        &mut pdf,
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    write_obj(
        &mut pdf,
        4,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
    );
    write_obj(
        &mut pdf,
        5,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>",
    );

    // Page & Stream objects
    for (i, page) in pages.iter().enumerate() {
        let page_id = 6 + i * 2;
        let stream_id = page_id + 1;
        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> \
             /Contents {stream_id} 0 R >>"
        );
        write_obj(&mut pdf, page_id, page_dict.as_bytes());

        let mut stream_obj = Vec::with_capacity(page.stream.len() + 64);
        let _ = write!(stream_obj, "<< /Length {} >>\nstream\n", page.stream.len());
        stream_obj.extend_from_slice(&page.stream);
        stream_obj.extend_from_slice(b"endstream");
        write_obj(&mut pdf, stream_id, &stream_obj);
    }

    let xref_offset = pdf.len();
    let _ = writeln!(pdf, "xref\n0 {}", total_objects + 1);
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for &offset in &offsets[1..] {
        let _ = writeln!(pdf, "{offset:010} 00000 n ");
    }
    let _ = write!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objects + 1
    );
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campsite::{Campsite, DataSource, OpeningPeriod},
        gpx::{Side, parse_gpx},
    };

    fn eastbound_track(length_km: f64) -> GpxTrack {
        // At lat 47.5, 1 degree longitude is ~75.15 km.
        let km_per_deg_lon = 111.32 * 47.5_f64.to_radians().cos();
        let steps = (length_km.ceil() as usize).max(2);
        let mut xml = String::from(
            r#"<gpx version="1.1"><trk><name>Loire à Vélo — Blois à Tours</name><trkseg>"#,
        );
        for i in 0..=steps {
            let frac = i as f64 / steps as f64;
            let lon = 1.0 + (length_km * frac) / km_per_deg_lon;
            let _ = write!(xml, r#"<trkpt lat="47.50000" lon="{lon:.6}"/>"#);
        }
        xml.push_str("</trkseg></trk></gpx>");
        parse_gpx(&xml, "loire").unwrap()
    }

    fn place_at_km(track: &GpxTrack, km: f64, name: &str, kind: PlaceKind) -> NamedPlace {
        let (lat, lon) = track.point_at_km(km).unwrap();
        NamedPlace {
            name: name.into(),
            kind,
            lat,
            lon,
        }
    }

    #[test]
    fn builds_7km_stages_rounding_to_nearest_places_and_interleaving_campsites() {
        let track = eastbound_track(30.0);
        let places = vec![
            place_at_km(&track, 0.2, "Blois", PlaceKind::City),
            place_at_km(&track, 7.05, "Les Grands Champs", PlaceKind::Locality),
            place_at_km(&track, 7.8, "Chouzy-sur-Cisse", PlaceKind::Village),
            place_at_km(&track, 16.4, "Chaumont-sur-Loire", PlaceKind::Village),
            place_at_km(&track, 22.9, "Chargé", PlaceKind::Village),
            place_at_km(&track, 29.8, "Amboise", PlaceKind::Town),
        ];
        let campsites = vec![
            MatchedCampsite {
                campsite: Campsite {
                    phone: Some("+33 2 54 79 93 57".into()),
                    city: Some("Vineuil".into()),
                    stars: Some(3),
                    opening_hours: Some("01 Apr – 30 Sep".into()),
                    opening_periods: vec![OpeningPeriod::new(4, 1, 9, 30).unwrap()],
                    source: DataSource::Merged,
                    ..Campsite::fixture("c1", "Val de Blois", 47.5, 1.02)
                },
                route_km: 1.5,
                detour_km: 0.6,
                side: Side::Left,
            },
            MatchedCampsite {
                campsite: Campsite {
                    phone: Some("+33 2 54 20 46 96".into()),
                    city: Some("Chaumont-sur-Loire".into()),
                    stars: Some(2),
                    municipal: true,
                    ..Campsite::fixture("c2", "Camping des Cèdres", 47.5, 1.21)
                },
                route_km: 15.8,
                detour_km: 0.4,
                side: Side::Right,
            },
            MatchedCampsite {
                campsite: Campsite {
                    phone: Some("+33 2 47 57 23 37".into()),
                    city: Some("Amboise".into()),
                    stars: Some(4),
                    ..Campsite::fixture("c3", "Île d'Or", 47.5, 1.39)
                },
                route_km: 29.5,
                detour_km: 0.2,
                side: Side::Left,
            },
        ];

        let rb = build_roadbook(&track, &places, &campsites, DEFAULT_STEP_KM, 5.0);
        assert_eq!(rb.legs.len(), 4);
        assert_eq!(rb.legs[0].from.name, "Blois");
        assert_eq!(
            rb.legs[0].to.name, "Chouzy-sur-Cisse",
            "village near 7 km must beat a tiny locality right on 7 km"
        );
        assert_eq!(rb.legs[1].from.name, "Chouzy-sur-Cisse");
        assert_eq!(rb.legs[1].to.name, "Chaumont-sur-Loire");
        assert_eq!(rb.legs[2].from.name, "Chaumont-sur-Loire");
        assert_eq!(rb.legs[2].to.name, "Chargé");
        assert_eq!(rb.legs[3].from.name, "Chargé");
        assert_eq!(rb.legs[3].to.name, "Amboise");

        // Exact continuity A->B, B->C, C->D and total distance preservation.
        for pair in rb.legs.windows(2) {
            assert_eq!(pair[0].to.name, pair[1].from.name);
        }
        let sum_km: f64 = rb.legs.iter().map(|l| l.distance_km).sum();
        assert!((sum_km - track.total_km).abs() < 1e-6);

        // Interleaved campsites appear in exact containing legs.
        assert_eq!(rb.legs[0].campsites.len(), 1);
        assert_eq!(rb.legs[0].campsites[0].campsite.name, "Val de Blois");
        assert_eq!(rb.legs[1].campsites.len(), 1);
        assert_eq!(rb.legs[1].campsites[0].campsite.name, "Camping des Cèdres");
        assert!(rb.legs[2].campsites.is_empty());
        assert_eq!(rb.legs[3].campsites.len(), 1);
        assert_eq!(rb.legs[3].campsites[0].campsite.name, "Île d'Or");
    }

    #[test]
    fn snaps_to_nearest_distant_commune_when_no_place_exists_near_7km() {
        let track = eastbound_track(28.0);
        let places = vec![
            place_at_km(&track, 0.0, "Départ-Ville", PlaceKind::Town),
            place_at_km(&track, 11.5, "Village-du-Milieu", PlaceKind::Village),
            place_at_km(&track, 28.0, "Arrivée-Ville", PlaceKind::Town),
        ];

        let rb = build_roadbook(&track, &places, &[], DEFAULT_STEP_KM, 5.0);
        assert_eq!(rb.legs.len(), 2);
        assert_eq!(rb.legs[0].from.name, "Départ-Ville");
        assert_eq!(rb.legs[0].to.name, "Village-du-Milieu");
        assert!((rb.legs[0].distance_km - 11.5).abs() < 0.15);
        assert_eq!(rb.legs[1].from.name, "Village-du-Milieu");
        assert_eq!(rb.legs[1].to.name, "Arrivée-Ville");
        assert!((rb.legs[1].distance_km - 16.5).abs() < 0.15);
    }

    #[test]
    fn generates_valid_printable_html_and_multipage_pdf_with_valid_xref() {
        let track = eastbound_track(160.0);
        let mut places = Vec::new();
        let mut campsites = Vec::new();
        for i in 0..=22 {
            let km = (i as f64) * 7.2;
            if km <= track.total_km {
                places.push(place_at_km(
                    &track,
                    km,
                    &format!("Commune d'Été {i}"),
                    PlaceKind::Village,
                ));
                let (lat, lon) = track.point_at_km(km).unwrap();
                campsites.push(MatchedCampsite {
                    campsite: Campsite {
                        phone: Some(format!("+33 2 54 00 {:02} {:02}", i, i + 10)),
                        address: Some("12 Rue de l'Écluse".into()),
                        postcode: Some("41150".into()),
                        city: Some(format!("Commune d'Été {i}")),
                        stars: Some(((i % 5) + 1) as u8),
                        municipal: i % 2 == 0,
                        opening_hours: Some("01 Apr – 30 Sep".into()),
                        ..Campsite::fixture(
                            &format!("id-{i}"),
                            &format!("Camping Cœur {i}"),
                            lat,
                            lon,
                        )
                    },
                    route_km: km,
                    detour_km: 0.4,
                    side: Side::Left,
                });
            }
        }

        let rb = build_roadbook(&track, &places, &campsites, DEFAULT_STEP_KM, 5.0);
        assert!(rb.legs.len() >= 18);

        let html = to_printable_html(&rb, true);
        assert!(html.contains("@media print"));
        assert!(html.contains("window.print()"));
        assert!(html.contains("Commune d&#39;Été 0"));
        assert!(html.contains("Camp. Cœur 0"));

        let md = to_markdown(&rb);
        assert!(md.contains("Commune d'Été 0 → Commune d'Été 1"));
        assert!(md.contains("Camp. Cœur 0"));

        let pdf = to_pdf(&rb);
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));

        // Verify every xref byte offset points directly to its object header!
        let text = String::from_utf8_lossy(&pdf);
        let xref_pos = text.rfind("\nxref\n").expect("xref table") + 1;
        let xref_block = &text[xref_pos..];
        let mut lines = xref_block.lines();
        assert_eq!(lines.next(), Some("xref"));
        let header: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
        let obj_count: usize = header[1].parse().unwrap();
        assert!(
            obj_count > 9,
            "long roadbook should produce multiple PDF pages"
        );
        assert_eq!(lines.next(), Some("0000000000 65535 f "));
        for id in 1..obj_count {
            let entry = lines.next().unwrap();
            let offset: usize = entry[..10].parse().unwrap();
            let expected_prefix = format!("{id} 0 obj\n");
            assert_eq!(
                &pdf[offset..offset + expected_prefix.len()],
                expected_prefix.as_bytes(),
                "xref offset for obj {id} must match exact byte position"
            );
        }
        assert!(text.contains("Page 2 / "), "expected multi-page footer");

        // Large bike-readable font size scales HTML CSS and creates more PDF pages with valid xref.
        let rb_bike = rb
            .clone()
            .with_font_percent(RoadbookFontPercent::nearest(220));
        let html_bike = to_printable_html(&rb_bike, false);
        assert!(html_bike.contains("--s: 2.20"));
        assert!(html_bike.contains("text 220%"));

        let pdf_bike = to_pdf(&rb_bike);
        let text_bike = String::from_utf8_lossy(&pdf_bike);
        let bike_pages =
            text_bike.matches("/Type /Page\n").count() + text_bike.matches("/Type /Page ").count();
        let std_pages =
            text.matches("/Type /Page\n").count() + text.matches("/Type /Page ").count();
        assert!(
            bike_pages > std_pages,
            "220% bike-readable PDF should paginate across more pages than 100% ({bike_pages} vs {std_pages})"
        );
    }

    #[test]
    fn abbreviates_french_places_campsites_and_addresses_cleanly() {
        assert_eq!(
            abbreviate_place("Saint-Pierre-des-Corps"),
            "St-Pierre-des-Corps"
        );
        assert_eq!(
            abbreviate_place("Sainte-Maure-de-Touraine"),
            "Ste-Maure-de-Touraine"
        );
        assert_eq!(abbreviate_place("Saintes"), "Saintes");
        assert_eq!(
            abbreviate_place("Saintes-Maries-de-la-Mer"),
            "Stes-Maries-de-la-Mer"
        );
        assert_eq!(abbreviate_place("Chaumont-sur-Loire"), "Chaumont-s/Loire");
        assert_eq!(abbreviate_place("Notre-Dame-d'Oé"), "N.-D.-d'Oé");
        assert_eq!(abbreviate_place("Toussaint"), "Toussaint");

        assert_eq!(
            abbreviate_address("10 Avenue du Général de Gaulle, 41150 Chaumont-sur-Loire"),
            "10 av. du Gén. de Gaulle, 41150 Chaumont-s/Loire"
        );
        assert_eq!(
            abbreviate_address("Route de Chambord, 41250 Bracieux"),
            "Rte de Chambord, 41250 Bracieux"
        );
        assert_eq!(
            abbreviate_address("Route Départementale 951, Chemin de Saint-Dyé"),
            "RD 951, ch. de St-Dyé"
        );
        assert_eq!(
            abbreviate_address("24 Boulevard du Maréchal Leclerc, Impasse des Lilas"),
            "24 bd du Mal Leclerc, imp. des Lilas"
        );

        assert_eq!(
            abbreviate_campsite_name("Camping Municipal de Saint-Dyé-sur-Loire"),
            "Camp. Mun. de St-Dyé-s/Loire"
        );
        assert_eq!(
            abbreviate_campsite_name("Aire Naturelle de Camping du Fleuve"),
            "Aire nat. de Camp. du Fleuve"
        );
        assert_eq!(abbreviate_campsite_name("Camping"), "Camping");
        assert_eq!(compact_opening("01 Apr – 30 Sep"), "01 Apr–30 Sep");

        // Verify wrap_text strictly bounds even very long hyphenated words at 220% zoom.
        let max_w = 240.0;
        let lines = wrap_text(
            "St-Germain-des-Prés-en-Vallée-de-la-Loire",
            max_w,
            22.0,
            true,
        );
        assert!(lines.len() >= 2);
        for line in &lines {
            assert!(
                measure_text(line, 22.0, true) <= max_w + 1e-3,
                "wrapped line `{line}` exceeded max_w={max_w}"
            );
        }
    }
}
