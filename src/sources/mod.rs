pub mod datatourisme;
pub mod geocode;
pub mod overpass;

use crate::{
    campsite::{Campsite, MatchedCampsite, match_campsites_to_track},
    checked::RadiusKm,
    gpx::GpxTrack,
};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct QueryOutcome {
    pub matches: Vec<MatchedCampsite>,
    pub from_overpass_cache: bool,
    pub overpass_count: usize,
    pub datatourisme_used: bool,
    pub warning: Option<String>,
}

/// Queries live OpenStreetMap Overpass (with disk cache) and merges with the
/// local DATAtourisme France cache when available.
pub fn query_track_campsites(
    track: &GpxTrack,
    radius: RadiusKm,
    exclude_campervan_only: bool,
    datatourisme: &[Campsite],
    overpass_cache_dir: &Path,
    force_refresh: bool,
) -> Result<QueryOutcome, String> {
    let overpass_res =
        overpass::fetch_corridor(track, radius, overpass_cache_dir, force_refresh);

    let datatourisme_used = !datatourisme.is_empty() && track.bbox.overlaps_france();
    let mut combined = Vec::new();
    let mut from_overpass_cache = false;
    let mut overpass_count = 0;
    let mut warning = None;

    match overpass_res {
        Ok(res) => {
            from_overpass_cache = res.from_cache;
            overpass_count = res.campsites.len();
            combined.extend(res.campsites);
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
        geocode::fill_missing_french_addresses(&mut matches);
    }

    Ok(QueryOutcome {
        matches,
        from_overpass_cache,
        overpass_count,
        datatourisme_used,
        warning,
    })
}
