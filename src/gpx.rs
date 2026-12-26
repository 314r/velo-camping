use serde::{Deserialize, Serialize};
use std::{
    f64::consts::PI,
    fmt,
    path::{Path, PathBuf},
};

const EARTH_RADIUS_KM: f64 = 6_371.008_8;
const KM_PER_DEG_LAT: f64 = EARTH_RADIUS_KM * PI / 180.0;
const CHUNK_STRIDE: usize = 64;
const SHARED_BOUNDARY_VERTEX: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BBox {
    pub min_lat: f64,
    pub max_lat: f64,
    pub min_lon: f64,
    pub max_lon: f64,
}

impl BBox {
    fn from_point(lat: f64, lon: f64) -> Self {
        Self {
            min_lat: lat,
            max_lat: lat,
            min_lon: lon,
            max_lon: lon,
        }
    }

    fn extend(&mut self, lat: f64, lon: f64) {
        self.min_lat = self.min_lat.min(lat);
        self.max_lat = self.max_lat.max(lat);
        self.min_lon = self.min_lon.min(lon);
        self.max_lon = self.max_lon.max(lon);
    }

    pub fn contains_padded(&self, lat: f64, lon: f64, pad_km: f64) -> bool {
        let cos_lat = self
            .min_lat
            .abs()
            .max(self.max_lat.abs())
            .min(89.0)
            .to_radians()
            .cos()
            .max(0.01);
        self.contains_padded_with_cos(lat, lon, pad_km, cos_lat)
    }

    #[inline]
    fn contains_padded_with_cos(&self, lat: f64, lon: f64, pad_km: f64, cos_lat: f64) -> bool {
        let dlat = pad_km / KM_PER_DEG_LAT;
        if lat < self.min_lat - dlat || lat > self.max_lat + dlat {
            return false;
        }
        let dlon = pad_km / (KM_PER_DEG_LAT * cos_lat);
        lon >= self.min_lon - dlon && lon <= self.max_lon + dlon
    }

    pub fn overlaps_france(&self) -> bool {
        self.max_lat >= 41.2 && self.min_lat <= 51.2 && self.max_lon >= -5.3 && self.min_lon <= 9.7
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackPoint {
    pub lat: f64,
    pub lon: f64,
    pub ele: Option<f64>,
    pub cumulative_km: f64,
    pub segment: usize,
}

#[derive(Clone, Debug)]
struct SegmentChunk {
    start_idx: usize,
    end_idx: usize,
    bbox: BBox,
    cos_lat: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpxWaypoint {
    pub lat: f64,
    pub lon: f64,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct GpxTrack {
    pub name: String,
    pub path: PathBuf,
    pub points: Vec<TrackPoint>,
    pub waypoints: Vec<GpxWaypoint>,
    pub total_km: f64,
    pub bbox: BBox,
    pub fingerprint: String,
    chunks: Vec<SegmentChunk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    OnRoute,
}

impl Side {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::OnRoute => "On route",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Left => "L",
            Self::Right => "R",
            Self::OnRoute => "•",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteMatch {
    pub route_km: f64,
    pub detour_km: f64,
    pub side: Side,
}

#[derive(Debug)]
pub enum GpxError {
    Io(std::io::Error),
    Xml(roxmltree::Error),
    NoTrackPoints,
}

impl fmt::Display for GpxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "Could not read GPX file: {err}"),
            Self::Xml(err) => write!(f, "Invalid GPX XML: {err}"),
            Self::NoTrackPoints => write!(f, "No valid track or route points found in GPX file"),
        }
    }
}

impl std::error::Error for GpxError {}

impl From<std::io::Error> for GpxError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<roxmltree::Error> for GpxError {
    fn from(value: roxmltree::Error) -> Self {
        Self::Xml(value)
    }
}

pub fn load_gpx(path: &Path) -> Result<GpxTrack, GpxError> {
    let xml = std::fs::read_to_string(path)?;
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Itinerary");
    let mut track = parse_gpx(&xml, fallback)?;
    track.path = path.to_path_buf();
    Ok(track)
}

pub fn parse_gpx(xml: &str, fallback_name: &str) -> Result<GpxTrack, GpxError> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();

    let mut name: Option<String> = None;
    let mut raw_segments: Vec<Vec<(f64, f64, Option<f64>)>> = Vec::new();
    let mut waypoints: Vec<GpxWaypoint> = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "metadata" => {
                if name.is_none() {
                    name = child_text(child, "name");
                }
            }
            "wpt" => {
                if let Some(wpt) = parse_waypoint(child) {
                    waypoints.push(wpt);
                }
            }
            "trk" => {
                if let Some(trk_name) = child_text(child, "name") {
                    name = Some(trk_name);
                }
                for seg in child
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "trkseg")
                {
                    let pts = collect_points(seg, "trkpt");
                    if !pts.is_empty() {
                        raw_segments.push(pts);
                    }
                }
            }
            _ => {}
        }
    }

    if raw_segments.is_empty() {
        for child in root
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "rte")
        {
            if name.is_none() {
                name = child_text(child, "name");
            }
            let pts = collect_points(child, "rtept");
            if !pts.is_empty() {
                raw_segments.push(pts);
            }
        }
    }

    if raw_segments.is_empty() {
        return Err(GpxError::NoTrackPoints);
    }

    let mut points = Vec::new();
    let mut cumulative_km = 0.0;
    let mut bbox: Option<BBox> = None;

    for (seg_idx, seg_pts) in raw_segments.into_iter().enumerate() {
        let mut prev: Option<(f64, f64)> = None;
        for (lat, lon, ele) in seg_pts {
            if let Some((plat, plon)) = prev {
                cumulative_km += haversine_km(plat, plon, lat, lon);
            }
            prev = Some((lat, lon));
            match &mut bbox {
                Some(b) => b.extend(lat, lon),
                None => bbox = Some(BBox::from_point(lat, lon)),
            }
            points.push(TrackPoint {
                lat,
                lon,
                ele,
                cumulative_km,
                segment: seg_idx,
            });
        }
    }

    let bbox = bbox.ok_or(GpxError::NoTrackPoints)?;
    let fingerprint = fingerprint_points(&points);
    let chunks = build_chunks(&points);

    Ok(GpxTrack {
        name: name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback_name.to_owned()),
        path: PathBuf::new(),
        total_km: cumulative_km,
        points,
        waypoints,
        bbox,
        fingerprint,
        chunks,
    })
}

fn parse_waypoint(node: roxmltree::Node<'_, '_>) -> Option<GpxWaypoint> {
    let lat: f64 = node.attribute("lat")?.trim().parse().ok()?;
    let lon: f64 = node.attribute("lon")?.trim().parse().ok()?;
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return None;
    }
    let name = child_text(node, "name")?;
    Some(GpxWaypoint { lat, lon, name })
}

fn child_text(node: roxmltree::Node<'_, '_>, tag: &str) -> Option<String> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn collect_points(parent: roxmltree::Node<'_, '_>, tag: &str) -> Vec<(f64, f64, Option<f64>)> {
    parent
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == tag)
        .filter_map(|pt| {
            let lat: f64 = pt.attribute("lat")?.trim().parse().ok()?;
            let lon: f64 = pt.attribute("lon")?.trim().parse().ok()?;
            if !lat.is_finite()
                || !lon.is_finite()
                || !(-90.0..=90.0).contains(&lat)
                || !(-180.0..=180.0).contains(&lon)
            {
                return None;
            }
            let ele = child_text(pt, "ele")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite());
            Some((lat, lon, ele))
        })
        .collect()
}

fn build_chunks(points: &[TrackPoint]) -> Vec<SegmentChunk> {
    if points.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < points.len() {
        let end = (start + CHUNK_STRIDE).min(points.len() - 1);
        let mut bbox = BBox::from_point(points[start].lat, points[start].lon);
        for p in &points[start + 1..=end] {
            bbox.extend(p.lat, p.lon);
        }
        let cos_lat = bbox
            .min_lat
            .abs()
            .max(bbox.max_lat.abs())
            .min(89.0)
            .to_radians()
            .cos()
            .max(0.01);
        chunks.push(SegmentChunk {
            start_idx: start,
            end_idx: end,
            bbox,
            cos_lat,
        });
        if end == points.len() - 1 {
            break;
        }
        start = end;
    }
    chunks
}

fn fingerprint_points(points: &[TrackPoint]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let prime: u64 = 0x0000_0100_0000_01b3;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(prime);
        }
    };
    mix(&(points.len() as u64).to_le_bytes());
    let step = (points.len() / 256).max(1);
    for p in points.iter().step_by(step) {
        let lat_q = (p.lat * 1e5).round() as i64;
        let lon_q = (p.lon * 1e5).round() as i64;
        mix(&lat_q.to_le_bytes());
        mix(&lon_q.to_le_bytes());
    }
    if let Some(last) = points.last() {
        let lat_q = (last.lat * 1e5).round() as i64;
        let lon_q = (last.lon * 1e5).round() as i64;
        mix(&lat_q.to_le_bytes());
        mix(&lon_q.to_le_bytes());
    }
    format!("{hash:016x}")
}

impl GpxTrack {
    pub fn project(&self, lat: f64, lon: f64, max_radius_km: f64) -> Option<RouteMatch> {
        if self.points.is_empty() || !self.bbox.contains_padded(lat, lon, max_radius_km) {
            return None;
        }

        if self.points.len() == 1 {
            let p = self.points[0];
            let d = haversine_km(lat, lon, p.lat, p.lon);
            return (d <= max_radius_km).then_some(RouteMatch {
                route_km: 0.0,
                detour_km: d,
                side: Side::OnRoute,
            });
        }

        let max_sq = max_radius_km * max_radius_km;
        let query_cos = lat.to_radians().cos().max(0.01);
        let scale_x = KM_PER_DEG_LAT * query_cos;
        let scale_y = KM_PER_DEG_LAT;
        let px = lon * scale_x;
        let py = lat * scale_y;

        let mut best_sq = max_sq;
        let mut best_hit: Option<(TrackPoint, TrackPoint, f64, f64, f64)> = None;

        for chunk in &self.chunks {
            if !chunk
                .bbox
                .contains_padded_with_cos(lat, lon, max_radius_km, chunk.cos_lat)
            {
                continue;
            }
            for i in chunk.start_idx..chunk.end_idx {
                let a = self.points[i];
                let b = self.points[i + 1];
                if a.segment != b.segment {
                    continue;
                }
                let ax = a.lon * scale_x;
                let ay = a.lat * scale_y;
                let abx = b.lon * scale_x - ax;
                let aby = b.lat * scale_y - ay;
                let apx = px - ax;
                let apy = py - ay;
                let ab_len_sq = abx * abx + aby * aby;
                let t = if ab_len_sq <= 1e-12 {
                    0.0
                } else {
                    ((apx * abx + apy * aby) / ab_len_sq).clamp(0.0, 1.0)
                };
                let dx = px - (ax + t * abx);
                let dy = py - (ay + t * aby);
                let detour_sq = dx * dx + dy * dy;
                if detour_sq <= best_sq && (best_hit.is_none() || detour_sq < best_sq) {
                    best_sq = detour_sq;
                    best_hit = Some((a, b, t, ab_len_sq, abx * apy - aby * apx));
                }
            }
        }

        let (a, b, t, ab_len_sq, cross) = best_hit?;
        let detour_km = best_sq.sqrt();
        let route_km = a.cumulative_km + t * (b.cumulative_km - a.cumulative_km);
        let side = if detour_km < 0.05 || ab_len_sq <= 1e-12 {
            Side::OnRoute
        } else if cross > 0.0 {
            Side::Left
        } else {
            Side::Right
        };
        Some(RouteMatch {
            route_km,
            detour_km,
            side,
        })
    }

    pub fn project_all_passes(
        &self,
        lat: f64,
        lon: f64,
        max_radius_km: f64,
        min_separation_km: f64,
    ) -> Vec<RouteMatch> {
        if self.points.is_empty() || !self.bbox.contains_padded(lat, lon, max_radius_km) {
            return Vec::new();
        }
        if self.points.len() == 1 {
            let p = self.points[0];
            let d = haversine_km(lat, lon, p.lat, p.lon);
            return if d <= max_radius_km {
                vec![RouteMatch {
                    route_km: 0.0,
                    detour_km: d,
                    side: Side::OnRoute,
                }]
            } else {
                Vec::new()
            };
        }

        let max_sq = max_radius_km * max_radius_km;
        let query_cos = lat.to_radians().cos().max(0.01);
        let scale_x = KM_PER_DEG_LAT * query_cos;
        let scale_y = KM_PER_DEG_LAT;
        let px = lon * scale_x;
        let py = lat * scale_y;

        let mut passes: Vec<RouteMatch> = Vec::new();

        for chunk in &self.chunks {
            if !chunk
                .bbox
                .contains_padded_with_cos(lat, lon, max_radius_km, chunk.cos_lat)
            {
                continue;
            }
            for i in chunk.start_idx..chunk.end_idx {
                let a = self.points[i];
                let b = self.points[i + 1];
                if a.segment != b.segment {
                    continue;
                }
                let ax = a.lon * scale_x;
                let ay = a.lat * scale_y;
                let abx = b.lon * scale_x - ax;
                let aby = b.lat * scale_y - ay;
                let apx = px - ax;
                let apy = py - ay;
                let ab_len_sq = abx * abx + aby * aby;
                let t = if ab_len_sq <= 1e-12 {
                    0.0
                } else {
                    ((apx * abx + apy * aby) / ab_len_sq).clamp(0.0, 1.0)
                };
                let dx = px - (ax + t * abx);
                let dy = py - (ay + t * aby);
                let detour_sq = dx * dx + dy * dy;
                if detour_sq > max_sq {
                    continue;
                }
                let detour_km = detour_sq.sqrt();
                let route_km = a.cumulative_km + t * (b.cumulative_km - a.cumulative_km);
                let cross = abx * apy - aby * apx;
                let side = if detour_km < 0.05 || ab_len_sq <= 1e-12 {
                    Side::OnRoute
                } else if cross > 0.0 {
                    Side::Left
                } else {
                    Side::Right
                };
                let candidate = RouteMatch {
                    route_km,
                    detour_km,
                    side,
                };
                if let Some(last) = passes.last_mut()
                    && (candidate.route_km - last.route_km).abs() < min_separation_km
                {
                    if candidate.detour_km < last.detour_km {
                        *last = candidate;
                    }
                } else {
                    passes.push(candidate);
                }
            }
        }
        passes
    }

    pub fn point_at_km(&self, target_km: f64) -> Option<(f64, f64)> {
        let first = self.points.first()?;
        if self.points.len() == 1 || target_km <= 0.0 {
            return Some((first.lat, first.lon));
        }
        let last = self.points.last()?;
        if target_km >= self.total_km {
            return Some((last.lat, last.lon));
        }
        let idx = self
            .points
            .partition_point(|p| p.cumulative_km < target_km)
            .min(self.points.len() - 1);
        if idx == 0 {
            return Some((first.lat, first.lon));
        }
        let a = self.points[idx - 1];
        let b = self.points[idx];
        let span = b.cumulative_km - a.cumulative_km;
        if span <= 1e-9 || a.segment != b.segment {
            return Some((b.lat, b.lon));
        }
        let t = ((target_km - a.cumulative_km) / span).clamp(0.0, 1.0);
        Some((a.lat + t * (b.lat - a.lat), a.lon + t * (b.lon - a.lon)))
    }

    pub fn simplified_chunks(
        &self,
        tolerance_km: f64,
        max_points_per_chunk: usize,
    ) -> Vec<Vec<(f64, f64)>> {
        let mut result = Vec::new();
        let mut start = 0;
        while start < self.points.len() {
            let seg = self.points[start].segment;
            let mut end = start + 1;
            while end < self.points.len() && self.points[end].segment == seg {
                end += 1;
            }
            let coords: Vec<(f64, f64)> = self.points[start..end]
                .iter()
                .map(|p| (p.lat, p.lon))
                .collect();
            let simplified = douglas_peucker(&coords, tolerance_km);
            let max_pts = max_points_per_chunk.max(2);
            if simplified.len() <= max_pts {
                if !simplified.is_empty() {
                    result.push(simplified);
                }
            } else {
                let mut offset = 0;
                while offset < simplified.len() {
                    let chunk_end = (offset + max_pts).min(simplified.len());
                    result.push(simplified[offset..chunk_end].to_vec());
                    if chunk_end == simplified.len() {
                        break;
                    }
                    offset = chunk_end - SHARED_BOUNDARY_VERTEX;
                }
            }
            start = end;
        }
        result
    }
}

pub fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let lat1 = lat1.to_radians();
    let lat2 = lat2.to_radians();
    let a = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().min(1.0).asin();
    EARTH_RADIUS_KM * c
}

fn douglas_peucker(points: &[(f64, f64)], tolerance_km: f64) -> Vec<(f64, f64)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let tol_sq = tolerance_km * tolerance_km;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;

    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = points[start];
        let b = points[end];
        let mid_lat = 0.5 * (a.0 + b.0);
        let scale_x = KM_PER_DEG_LAT * mid_lat.to_radians().cos().max(0.01);
        let scale_y = KM_PER_DEG_LAT;
        let ax = a.1 * scale_x;
        let ay = a.0 * scale_y;
        let abx = b.1 * scale_x - ax;
        let aby = b.0 * scale_y - ay;
        let ab_len_sq = abx * abx + aby * aby;

        let mut max_dist_sq = 0.0;
        let mut max_idx = None;
        for (i, &(lat, lon)) in points.iter().enumerate().take(end).skip(start + 1) {
            let px = lon * scale_x;
            let py = lat * scale_y;
            let t = if ab_len_sq <= 1e-12 {
                0.0
            } else {
                (((px - ax) * abx + (py - ay) * aby) / ab_len_sq).clamp(0.0, 1.0)
            };
            let dx = px - (ax + t * abx);
            let dy = py - (ay + t * aby);
            let d_sq = dx * dx + dy * dy;
            if d_sq > max_dist_sq {
                max_dist_sq = d_sq;
                max_idx = Some(i);
            }
        }
        if let Some(idx) = max_idx
            && max_dist_sq > tol_sq
        {
            keep[idx] = true;
            stack.push((start, idx));
            stack.push((idx, end));
        }
    }

    points
        .iter()
        .enumerate()
        .filter_map(|(i, &pt)| keep[i].then_some(pt))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GPX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="test" xmlns="http://www.topografix.com/GPX/1/1">
  <trk>
    <name>Loire Sample</name>
    <trkseg>
      <trkpt lat="47.9000" lon="1.9000"><ele>110</ele></trkpt>
      <trkpt lat="47.9000" lon="2.0000"><ele>112</ele></trkpt>
      <trkpt lat="47.9000" lon="2.1000"><ele>115</ele></trkpt>
    </trkseg>
  </trk>
</gpx>"#;

    #[test]
    fn parses_track_points_and_distances() {
        let track = parse_gpx(SAMPLE_GPX, "fallback").unwrap();
        assert_eq!(track.name, "Loire Sample");
        assert_eq!(track.points.len(), 3);
        assert!(track.total_km > 14.5 && track.total_km < 15.3);
        assert!(track.bbox.overlaps_france());
    }

    #[test]
    fn falls_back_to_route_points() {
        let rte_gpx = r#"<gpx version="1.1">
            <rte>
                <name>Route Only</name>
                <rtept lat="48.0" lon="-2.0"/>
                <rtept lat="48.1" lon="-2.0"/>
            </rte>
        </gpx>"#;
        let track = parse_gpx(rte_gpx, "fallback").unwrap();
        assert_eq!(track.name, "Route Only");
        assert_eq!(track.points.len(), 2);
        assert!((track.total_km - 11.12).abs() < 0.2);
    }

    #[test]
    fn rejects_empty_gpx() {
        let empty = r#"<gpx version="1.1"><trk><trkseg></trkseg></trk></gpx>"#;
        assert!(matches!(
            parse_gpx(empty, "x"),
            Err(GpxError::NoTrackPoints)
        ));
    }

    #[test]
    fn projects_within_and_outside_5km_corridor_with_side() {
        let track = parse_gpx(SAMPLE_GPX, "fallback").unwrap();
        let north_inside = track.project(47.94, 2.00, 5.0).unwrap();
        assert!(north_inside.detour_km > 4.2 && north_inside.detour_km < 4.7);
        assert_eq!(north_inside.side, Side::Left);
        assert!((north_inside.route_km - track.total_km / 2.0).abs() < 0.1);

        let south_inside = track.project(47.87, 2.00, 5.0).unwrap();
        assert_eq!(south_inside.side, Side::Right);

        assert!(track.project(47.95, 2.00, 5.0).is_none());
        assert!(track.project(47.95, 2.00, 6.0).is_some());
    }

    #[test]
    fn simplifies_and_chunks_long_tracks() {
        let mut xml = String::from(r#"<gpx><trk><trkseg>"#);
        for i in 0..300 {
            let lon = 1.0 + i as f64 * 0.01;
            let lat = 47.0 + (i as f64 * 0.2).sin() * 0.05;
            xml.push_str(&format!(r#"<trkpt lat="{lat:.5}" lon="{lon:.5}"/>"#));
        }
        xml.push_str(r#"</trkseg></trk></gpx>"#);
        let track = parse_gpx(&xml, "long").unwrap();
        let chunks = track.simplified_chunks(0.4, 40);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.len() <= 40));
        for pair in chunks.windows(2) {
            assert_eq!(pair[0].last(), pair[1].first());
        }
        let total_pts: usize = chunks.iter().map(Vec::len).sum();
        assert!(total_pts < 260);
    }

    #[test]
    fn parses_waypoints_interpolates_km_and_projects_multiple_passes() {
        let gpx = r#"<gpx version="1.1">
            <wpt lat="47.9000" lon="2.0000"><name>Midpoint Town</name></wpt>
            <trk><trkseg>
                <trkpt lat="47.9000" lon="1.9000"/>
                <trkpt lat="47.9000" lon="2.1000"/>
                <trkpt lat="47.9000" lon="1.9000"/>
            </trkseg></trk>
        </gpx>"#;
        let track = parse_gpx(gpx, "out-and-back").unwrap();
        assert_eq!(track.waypoints.len(), 1);
        assert_eq!(track.waypoints[0].name, "Midpoint Town");

        let mid = track.point_at_km(track.total_km * 0.25).unwrap();
        assert!((mid.0 - 47.9).abs() < 1e-4);
        assert!((mid.1 - 2.0).abs() < 1e-3);

        let passes = track.project_all_passes(47.9000, 2.0000, 1.0, 5.0);
        assert_eq!(passes.len(), 2);
        assert!((passes[0].route_km - track.total_km * 0.25).abs() < 0.2);
        assert!((passes[1].route_km - track.total_km * 0.75).abs() < 0.2);
    }
}
