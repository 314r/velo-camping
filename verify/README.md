# Query and DATAtourisme sync coherence

`camping` runs two background operations side by side: OpenStreetMap Overpass corridor queries and the French DATAtourisme dataset sync. Users can open a new GPX track, switch the corridor radius, toggle campervan-only exclusion, or press Refresh while either background task is still running.

`QueryCoherence.tla` models `QueryTracker` (`src/query.rs`) and `CampingApp`'s query and sync callbacks (`src/app.rs`), while TLC explores every interleaving of user actions and out-of-order background completions or errors.

## Promises verified

1. `DisplayedMatchesCurrentParams`: Displayed campsites always match the currently selected track, radius, and campervan toggle.
2. `NoStaleOverwrite`: A slow or superseded background query never overwrites newer displayed campsites.
3. `RefreshNotLostToDtSync`: A finishing DATAtourisme sync never downgrades an in-flight manual Refresh to a cached read.
4. `LoadingMatchesActiveTask`: The loading state stays true only while the active query task is running; stale failures never clear it.
5. `IdleDisplaysLatestDt`: When idle after a successful query, displayed campsites include the latest synced DATAtourisme version.

## Run it

```sh
verify/check
```

`verify/check` uses `mise` to run Java (`java@temurin-25.0.5.1+2.0.LTS`) and downloads TLC 1.7.4 into `target/verify/tla2tools-1.7.4.jar` (SHA-256 checked). CI runs it on every push and pull request.

- `verify/check --drift` checks only whether any covered Rust function changed since last confirmation.
- `verify/check --trace CASE RULE` prints the shortest counterexample in the code's words.
- `verify/check --config CASE` emits the TLC config for `/statechart`.
- `verify/check --confirm` updates the function fingerprints below after confirming the model still matches the code.

Exit codes: `0` when all rules hold and fingerprints match, `1` when an invariant breaks or a mistake replay slips through, `2` when covered Rust code drifted.

## Findings (fixed and replayed)

Two real races existed in `ca61a5f` before `QueryTracker` (`c15e116`):

1. **DATAtourisme sync downgraded manual Refresh** (`mistake-dt-sync-downgrades-refresh`). When `start_datatourisme_sync` finished, it called `run_corridor_query(false, cx)`, bumping `query_generation` and canceling an in-flight manual Refresh (`force_refresh = true`), replacing it with a cached Overpass read. `QueryTracker::start_query` now preserves `active.force_refresh` whenever parameters did not change.
2. **Failed radius change kept stale matches on screen** (`mistake-failed-radius-keeps-stale-matches`). Calling `set_radius` or `set_exclude_campervan_only` ran a new query without clearing `all_matches`; if Overpass failed, old `±5 km` matches stayed visible under the new `±10 km` header. `QueryTracker::start_query` now clears `displayed_params` and instructs `spawn_query_task` to clear `all_matches` immediately whenever parameters change.

## Bounds, assumptions, and exclusions

- **Bounds (`promise`):** 2 distinct tracks (`t1`, `t2`), 2 radii (`5`, `10`), `MaxId = 4` spawned queries, `MaxDtVer = 2` DATAtourisme sync generations.
- **Assumptions:** GPUI main-thread handlers run one at a time without preemption; each `spawn_query_task` background job returns at most once; `QueryId` does not wrap around 2^64. Overwriting `self.query_task = Some(...)` in `src/app.rs` also drops the previous GPUI task handle, making the TLA+ model's arbitrary completion ordering strictly more conservative than runtime.
- **Left out:** In-memory UI filters (stars, opening dates, phone, municipal, search text), HTTP retries inside `overpass::fetch_corridor_from_endpoints`, BAN reverse geocoding latency, map tile downloads, and the synchronous DATAtourisme preview inside `spawn_query_task` (which only populates current-params French matches when `datatourisme` is non-empty, in which case `query_track_campsites` falls back to DATAtourisme instead of returning `Err`). A pass covers this state machine within these bounds, not the whole application.

## Bug or modeling error?

Replay a counterexample directly against `QueryTracker` in `src/query.rs` (one call per action: `start_query`, `finish_query`, `fail_query`, `start_dt_sync`, `finish_dt_sync`, `fail_dt_sync`) and verify `CampingApp::spawn_query_task` honors the returned `(ticket, clear_stale)` tuple.

## Covered code

| File | Function | In the model | Confirmed |
|---|---|---|---|
| `src/query.rs` | `new` | Init | `c459612477ee` |
| `src/query.rs` | `is_loading` | active /= None | `03acaa22ac7e` |
| `src/query.rs` | `is_dt_syncing` | dt_syncing | `2fa5751c87eb` |
| `src/query.rs` | `start_query` | StartQueryWith | `3c2876018f8d` |
| `src/query.rs` | `finish_query` | FinishQuery | `d5f8539a2071` |
| `src/query.rs` | `fail_query` | FailQuery | `e40a80a33985` |
| `src/query.rs` | `start_dt_sync` | StartDtSync | `25d8fc40d040` |
| `src/query.rs` | `finish_dt_sync` | FinishDtSync | `50920d70d25e` |
| `src/query.rs` | `fail_dt_sync` | FailDtSync | `455373ea6efa` |
| `src/query.rs` | `current_displayed_matches` | DisplayedMatchesCurrentParams and IdleDisplaysLatestDt | `2048df5c317d` |
| `src/query.rs` | `displayed_params` | Left out: test-only getter for DisplayedMatchesCurrentParams | `f40f13e0d0a5` |
| `src/app.rs` | `new` | Init: initializes QueryTracker from initial cache | `2d5c479bbb42` |
| `src/app.rs` | `is_datatourisme_syncing` | dt_syncing | `0a196546141d` |
| `src/app.rs` | `start_datatourisme_sync` | StartDtSync, FinishDtSync, FailDtSync | `5ebf756e07d8` |
| `src/app.rs` | `open_gpx_path` | OpenGpx | `b776bd3a7596` |
| `src/app.rs` | `current_query_params` | Params tuple construction | `61fb168f5db5` |
| `src/app.rs` | `run_corridor_query` | OpenGpx, ChangeRadius, ToggleCampervan, ManualRefresh | `8c9406999164` |
| `src/app.rs` | `spawn_query_task` | StartQueryWith, FinishQuery, FailQuery | `9a82d28d962b` |
| `src/app.rs` | `set_radius` | ChangeRadius | `fcabafd7c09a` |
| `src/app.rs` | `set_exclude_campervan_only` | ToggleCampervan | `d4b7d03e11d4` |
| `src/app.rs` | `load_track_for_test` | Left out: synchronous test helper | `a84a03de9f18` |
| `src/app.rs` | `top_bar` | Left out: reads is_loading for Refresh button disabled state | `1067bd8d3337` |
| `src/app.rs` | `left_pane` | Left out: reads is_loading and current_displayed_matches for empty message | `aae20e9c6277` |
| `src/app.rs` | `footer` | Left out: reads is_loading for status text | `569c26180088` |
| `src/app.rs` | `render` | Left out: binds RefreshData action to run_corridor_query(true) | `7958a33b704a` |
