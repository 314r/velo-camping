--------------------------- MODULE QueryCoherence ---------------------------
(* Formal model of corridor query and DATAtourisme sync coherence in camping.
 *
 * Maps directly to:
 *   - src/query.rs: QueryTracker (start_query, finish_query, fail_query,
 *     start_dt_sync, finish_dt_sync, fail_dt_sync)
 *   - src/app.rs: CampingApp (open_gpx_path, set_radius,
 *     set_exclude_campervan_only, run_corridor_query, spawn_query_task,
 *     start_datatourisme_sync)
 *
 * Every user action and async callback runs atomically on the GPUI main
 * thread; background tasks in `in_flight` can finish or fail in any order.
 *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Tracks,      \* Set of distinct GPX track fingerprints, e.g. {"t1", "t2"}
    Radii,       \* Set of corridor radii in km, e.g. {5, 10}
    MaxId,       \* Finite bound on generated QueryId values
    MaxDtVer,    \* Finite bound on DATAtourisme sync generations
    None,        \* Sentinel for Option::None / QueryPhase::Idle
    Broken       \* Subset of mistake toggles to replay past or hypothetical bugs

VARIABLES
    cfg_radius,            \* Config.radius
    cfg_exclude_cc,        \* Config.exclude_campervan_only
    next_id,               \* QueryTracker.next_id
    dt_version,            \* QueryTracker.dt_version
    dt_syncing,            \* QueryTracker.dt_syncing
    current_params,        \* QueryTracker.current_params (Option<QueryParams>)
    active,                \* QueryTracker.phase (Idle -> None, Running(ticket) -> ticket)
    displayed,             \* CampingApp.all_matches metadata (None or [id, params, dt_ver])
    in_flight,             \* Background query tasks spawned by spawn_query_task
    pending_refresh,       \* Ghost: user pressed Refresh on current_params and it is not done
    last_applied_id,       \* Ghost: highest ticket id applied for current_params
    stale_overwrote,       \* Ghost: a stale or mismatched task overwrote displayed results
    stale_cleared_loading, \* Ghost: a stale failed task cleared loading for an active query
    last_query_failed      \* Ghost: the latest active query ended in Err

vars == <<
    cfg_radius, cfg_exclude_cc, next_id, dt_version, dt_syncing,
    current_params, active, displayed, in_flight,
    pending_refresh, last_applied_id, stale_overwrote,
    stale_cleared_loading, last_query_failed
>>

Params == [track : Tracks, radius : Radii, exclude_cc : BOOLEAN]
Ids == 1..MaxId
DtVersions == 0..MaxDtVer
Tickets == [id : Ids, params : Params, force : BOOLEAN, dt_ver : DtVersions]
Displays == [id : Ids, params : Params, dt_ver : DtVersions]

Init ==
    /\ cfg_radius \in Radii
    /\ cfg_exclude_cc = TRUE
    /\ next_id = 0
    /\ dt_version = 0
    /\ dt_syncing = FALSE
    /\ current_params = None
    /\ active = None
    /\ displayed = None
    /\ in_flight = {}
    /\ pending_refresh = FALSE
    /\ last_applied_id = 0
    /\ stale_overwrote = FALSE
    /\ stale_cleared_loading = FALSE
    /\ last_query_failed = FALSE

\* Helper matching QueryTracker::start_query + CampingApp::spawn_query_task.
StartQueryWith(p, force_req, new_dt_ver, from_dt_sync) ==
    /\ next_id < MaxId
    /\ LET params_changed == (current_params /= p)
           preserved_force ==
               IF from_dt_sync /\ "dt-sync-downgrades-refresh" \in Broken THEN
                   force_req
               ELSE IF params_changed THEN
                   force_req
               ELSE
                   force_req \/ (active /= None /\ active.force)
           new_id == next_id + 1
           ticket == [
               id |-> new_id,
               params |-> p,
               force |-> preserved_force,
               dt_ver |-> new_dt_ver
           ]
       IN
       /\ next_id' = new_id
       /\ current_params' = p
       /\ active' = ticket
       /\ displayed' =
            IF params_changed /\ "failed-radius-keeps-stale-matches" \notin Broken
            THEN None
            ELSE displayed
       /\ in_flight' = in_flight \cup {ticket}
       /\ pending_refresh' =
            IF params_changed THEN force_req ELSE (pending_refresh \/ force_req)
       /\ last_applied_id' = IF params_changed THEN 0 ELSE last_applied_id
       /\ last_query_failed' = FALSE
       /\ UNCHANGED <<stale_overwrote, stale_cleared_loading>>

\* CampingApp::open_gpx_path
OpenGpx ==
    \E t \in Tracks :
        LET p == [track |-> t, radius |-> cfg_radius, exclude_cc |-> cfg_exclude_cc]
        IN
        /\ StartQueryWith(p, FALSE, dt_version, FALSE)
        /\ UNCHANGED <<cfg_radius, cfg_exclude_cc, dt_version, dt_syncing>>

\* CampingApp::set_radius
ChangeRadius ==
    \E r \in Radii :
        /\ r /= cfg_radius
        /\ cfg_radius' = r
        /\ IF current_params = None THEN
               UNCHANGED <<
                   cfg_exclude_cc, next_id, dt_version, dt_syncing,
                   current_params, active, displayed, in_flight,
                   pending_refresh, last_applied_id, stale_overwrote,
                   stale_cleared_loading, last_query_failed
               >>
           ELSE
               LET p == [current_params EXCEPT !.radius = r]
               IN
               /\ StartQueryWith(p, FALSE, dt_version, FALSE)
               /\ UNCHANGED <<cfg_exclude_cc, dt_version, dt_syncing>>

\* CampingApp::set_exclude_campervan_only
ToggleCampervan ==
    /\ cfg_exclude_cc' = ~cfg_exclude_cc
    /\ IF current_params = None THEN
           UNCHANGED <<
               cfg_radius, next_id, dt_version, dt_syncing,
               current_params, active, displayed, in_flight,
               pending_refresh, last_applied_id, stale_overwrote,
               stale_cleared_loading, last_query_failed
           >>
       ELSE
           LET p == [current_params EXCEPT !.exclude_cc = ~cfg_exclude_cc]
           IN
           /\ StartQueryWith(p, FALSE, dt_version, FALSE)
           /\ UNCHANGED <<cfg_radius, dt_version, dt_syncing>>

\* CampingApp::run_corridor_query(true, cx) via Refresh button or Ctrl+R
ManualRefresh ==
    /\ current_params /= None
    /\ StartQueryWith(current_params, TRUE, dt_version, FALSE)
    /\ UNCHANGED <<cfg_radius, cfg_exclude_cc, dt_version, dt_syncing>>

\* CampingApp::start_datatourisme_sync -> QueryTracker::start_dt_sync
StartDtSync ==
    /\ ~dt_syncing
    /\ dt_version < MaxDtVer
    /\ dt_syncing' = TRUE
    /\ UNCHANGED <<
           cfg_radius, cfg_exclude_cc, next_id, dt_version,
           current_params, active, displayed, in_flight,
           pending_refresh, last_applied_id, stale_overwrote,
           stale_cleared_loading, last_query_failed
       >>

\* Background DATAtourisme sync succeeds -> QueryTracker::finish_dt_sync
FinishDtSync ==
    /\ dt_syncing
    /\ dt_version < MaxDtVer
    /\ LET next_ver == dt_version + 1
       IN
       /\ dt_syncing' = FALSE
       /\ dt_version' = next_ver
       /\ IF current_params = None \/ "dt-sync-skips-requery" \in Broken THEN
              UNCHANGED <<
                  cfg_radius, cfg_exclude_cc, next_id, current_params,
                  active, displayed, in_flight, pending_refresh,
                  last_applied_id, stale_overwrote, stale_cleared_loading,
                  last_query_failed
              >>
          ELSE
              /\ StartQueryWith(current_params, FALSE, next_ver, TRUE)
              /\ UNCHANGED <<cfg_radius, cfg_exclude_cc>>

\* Background DATAtourisme sync fails -> QueryTracker::fail_dt_sync
FailDtSync ==
    /\ dt_syncing
    /\ dt_syncing' = FALSE
    /\ UNCHANGED <<
           cfg_radius, cfg_exclude_cc, next_id, dt_version,
           current_params, active, displayed, in_flight,
           pending_refresh, last_applied_id, stale_overwrote,
           stale_cleared_loading, last_query_failed
       >>

\* Background corridor query succeeds -> QueryTracker::finish_query
FinishQuery ==
    \E task \in in_flight :
        /\ in_flight' = in_flight \ {task}
        /\ LET matches_active == (active /= None /\ active.id = task.id)
           IN
           IF matches_active \/ "stale-gen-overwrites-results" \in Broken THEN
               /\ active' = IF matches_active THEN None ELSE active
               /\ displayed' = [id |-> task.id, params |-> task.params, dt_ver |-> task.dt_ver]
               /\ stale_overwrote' = (
                    stale_overwrote
                    \/ (~matches_active)
                    \/ (task.id < last_applied_id)
                    \/ (task.params /= current_params)
                  )
               /\ last_applied_id' =
                    IF task.id > last_applied_id THEN task.id ELSE last_applied_id
               /\ pending_refresh' =
                    IF matches_active /\ task.force THEN FALSE ELSE pending_refresh
               /\ last_query_failed' =
                    IF matches_active THEN FALSE ELSE last_query_failed
           ELSE
               UNCHANGED <<
                   active, displayed, stale_overwrote, last_applied_id,
                   pending_refresh, last_query_failed
               >>
        /\ UNCHANGED <<
               cfg_radius, cfg_exclude_cc, next_id, dt_version,
               dt_syncing, current_params, stale_cleared_loading
           >>

\* Background corridor query fails -> QueryTracker::fail_query
FailQuery ==
    \E task \in in_flight :
        /\ in_flight' = in_flight \ {task}
        /\ LET matches_active == (active /= None /\ active.id = task.id)
           IN
           IF matches_active \/ "stale-gen-clears-loading" \in Broken THEN
               /\ active' = None
               /\ stale_cleared_loading' = (
                    stale_cleared_loading \/ (~matches_active /\ active /= None)
                  )
               /\ pending_refresh' = IF matches_active THEN FALSE ELSE pending_refresh
               /\ last_query_failed' = IF matches_active THEN TRUE ELSE last_query_failed
           ELSE
               UNCHANGED <<active, stale_cleared_loading, pending_refresh, last_query_failed>>
        /\ UNCHANGED <<
               cfg_radius, cfg_exclude_cc, next_id, dt_version,
               dt_syncing, current_params, displayed, last_applied_id, stale_overwrote
           >>

Next ==
    \/ OpenGpx
    \/ ChangeRadius
    \/ ToggleCampervan
    \/ ManualRefresh
    \/ StartDtSync
    \/ FinishDtSync
    \/ FailDtSync
    \/ FinishQuery
    \/ FailQuery

Spec == Init /\ [][Next]_vars

\* --- Invariants ------------------------------------------------------------

TypeOK ==
    /\ cfg_radius \in Radii
    /\ cfg_exclude_cc \in BOOLEAN
    /\ next_id \in 0..MaxId
    /\ dt_version \in DtVersions
    /\ dt_syncing \in BOOLEAN
    /\ current_params \in Params \cup {None}
    /\ active \in Tickets \cup {None}
    /\ displayed \in Displays \cup {None}
    /\ in_flight \subseteq Tickets
    /\ pending_refresh \in BOOLEAN
    /\ last_applied_id \in 0..MaxId
    /\ stale_overwrote \in BOOLEAN
    /\ stale_cleared_loading \in BOOLEAN
    /\ last_query_failed \in BOOLEAN

DisplayedMatchesCurrentParams ==
    displayed /= None => (current_params /= None /\ displayed.params = current_params)

NoStaleOverwrite ==
    ~stale_overwrote

RefreshNotLostToDtSync ==
    pending_refresh => (active /= None /\ active.force = TRUE)

LoadingMatchesActiveTask ==
    /\ (active /= None => \E t \in in_flight : t.id = active.id)
    /\ ~stale_cleared_loading

IdleDisplaysLatestDt ==
    (displayed /= None /\ active = None /\ ~last_query_failed) => displayed.dt_ver = dt_version

=============================================================================
