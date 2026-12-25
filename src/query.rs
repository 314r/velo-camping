#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryParams {
    pub track_fingerprint: String,
    pub radius_m: u32,
    pub exclude_campervan_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryId(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryTicket {
    pub id: QueryId,
    pub params: QueryParams,
    pub force_refresh: bool,
    pub dt_version: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum QueryPhase {
    #[default]
    Idle,
    Running(QueryTicket),
}

#[derive(Clone, Debug, Default)]
pub struct QueryTracker {
    next_id: u64,
    dt_version: u64,
    dt_syncing: bool,
    current_params: Option<QueryParams>,
    phase: QueryPhase,
    displayed_params: Option<QueryParams>,
    displayed_dt_version: u64,
}

impl QueryTracker {
    pub fn new(has_initial_dt_cache: bool) -> Self {
        let dt_version = u64::from(has_initial_dt_cache);
        Self {
            dt_version,
            ..Self::default()
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.phase, QueryPhase::Running(_))
    }

    pub fn is_dt_syncing(&self) -> bool {
        self.dt_syncing
    }

    pub fn start_query(&mut self, params: QueryParams, force_refresh: bool) -> (QueryTicket, bool) {
        let params_changed = self.current_params.as_ref() != Some(&params);
        let preserved_force = if params_changed {
            force_refresh
        } else {
            force_refresh
                || matches!(&self.phase, QueryPhase::Running(active) if active.force_refresh)
        };

        if params_changed {
            self.displayed_params = None;
        }
        self.current_params = Some(params.clone());
        self.next_id = self.next_id.wrapping_add(1);
        let ticket = QueryTicket {
            id: QueryId(self.next_id),
            params,
            force_refresh: preserved_force,
            dt_version: self.dt_version,
        };
        self.phase = QueryPhase::Running(ticket.clone());
        (ticket, params_changed)
    }

    pub fn finish_query(&mut self, ticket: &QueryTicket) -> bool {
        let matches_active = matches!(
            &self.phase,
            QueryPhase::Running(active) if active.id == ticket.id
        );
        if !matches_active {
            return false;
        }
        self.phase = QueryPhase::Idle;
        self.displayed_params = Some(ticket.params.clone());
        self.displayed_dt_version = ticket.dt_version;
        true
    }

    pub fn fail_query(&mut self, ticket: &QueryTicket) -> bool {
        let matches_active = matches!(
            &self.phase,
            QueryPhase::Running(active) if active.id == ticket.id
        );
        if !matches_active {
            return false;
        }
        self.phase = QueryPhase::Idle;
        true
    }

    pub fn start_dt_sync(&mut self) -> bool {
        if self.dt_syncing {
            return false;
        }
        self.dt_syncing = true;
        true
    }

    pub fn finish_dt_sync(&mut self) -> Option<(QueryTicket, bool)> {
        self.dt_syncing = false;
        self.dt_version = self.dt_version.wrapping_add(1);
        let params = self.current_params.clone()?;
        Some(self.start_query(params, false))
    }

    pub fn fail_dt_sync(&mut self) {
        self.dt_syncing = false;
    }

    pub fn current_displayed_matches(&self) -> bool {
        self.current_params.is_some()
            && self.displayed_params == self.current_params
            && self.displayed_dt_version == self.dt_version
    }

    #[cfg(test)]
    pub fn displayed_params(&self) -> Option<&QueryParams> {
        self.displayed_params.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(track: &str, radius_m: u32) -> QueryParams {
        QueryParams {
            track_fingerprint: track.into(),
            radius_m,
            exclude_campervan_only: true,
        }
    }

    #[test]
    fn dt_sync_completion_preserves_in_flight_forced_refresh() {
        let mut tracker = QueryTracker::new(false);
        assert!(tracker.start_dt_sync());
        let (refresh_ticket, clear) = tracker.start_query(params("t1", 5000), true);
        assert!(clear);
        assert!(refresh_ticket.force_refresh);

        let (merged_ticket, clear_again) = tracker.finish_dt_sync().unwrap();
        assert!(!clear_again);
        assert!(
            merged_ticket.force_refresh,
            "DATAtourisme sync must not downgrade an in-flight Refresh to a cached read"
        );
        assert!(!tracker.finish_query(&refresh_ticket));
        assert!(tracker.finish_query(&merged_ticket));
        assert!(tracker.current_displayed_matches());
    }

    #[test]
    fn changing_radius_clears_stale_display_even_if_new_query_fails() {
        let mut tracker = QueryTracker::new(true);
        let (t1, clear1) = tracker.start_query(params("t1", 5000), false);
        assert!(clear1);
        assert!(tracker.finish_query(&t1));
        assert!(tracker.current_displayed_matches());

        let (t2, clear2) = tracker.start_query(params("t1", 10_000), false);
        assert!(
            clear2,
            "changing radius must clear old matches before fetching"
        );
        assert!(
            tracker.displayed_params().is_none(),
            "changing radius must clear stale displayed_params immediately"
        );
        assert!(tracker.fail_query(&t2));
        assert!(!tracker.is_loading());
        assert!(tracker.displayed_params().is_none());
        assert!(!tracker.current_displayed_matches());
    }
}
