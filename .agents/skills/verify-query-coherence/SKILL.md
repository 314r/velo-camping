---
name: verify-query-coherence
description: "Formally verify camping's async Overpass corridor query and DATAtourisme sync state machine with TLC (verify/QueryCoherence.tla). Use whenever editing src/query.rs or query/sync orchestration in src/app.rs (open_gpx_path, set_radius, set_exclude_campervan_only, run_corridor_query, spawn_query_task, start_datatourisme_sync)."
---

# Verify Query Coherence

This skill checks that corridor queries and background DATAtourisme syncs in `camping` never display campsites for stale parameters, never let slow superseded tasks overwrite newer results or clear the loading state, never lose a manual Refresh to a finishing DATAtourisme sync, and never stay idle on stale DATAtourisme data after a sync succeeds.

## Coverage record

- **Model:** `verify/QueryCoherence.tla`
- **Runner:** `verify/check`
- **Covered code:** `src/query.rs` (`QueryTracker`) and `src/app.rs` (`new`, `is_datatourisme_syncing`, `start_datatourisme_sync`, `open_gpx_path`, `current_query_params`, `run_corridor_query`, `spawn_query_task`, `set_radius`, `set_exclude_campervan_only`). Exact function fingerprints live in `verify/README.md`.
- **Last confirmed sync commit:** `9bf9832` (update this SHA only after confirming the model describes the code at the new commit and running `verify/check --confirm`).

## When to run

Run this check before committing any edit to `src/query.rs` or to query/sync handling in `src/app.rs`. To test quickly whether your change touches covered code:

```sh
verify/check --drift
```

Exit code `2` lists every changed or newly added function that touches query or sync state.

## Run the verification

```sh
verify/check
```

`verify/check` runs TLC against `verify/QueryCoherence.tla` for `promise` (every invariant holds with zero dead actions) and all five `mistake-*` regression replays (each expected invariant breaks).

Read every TLC result with the `/statechart` skill. When `verify/check` reports a violation, `/statechart` presents the shortest failing path in plain words. When `verify/check` passes, `/statechart` draws the state transitions of the verified model. Pass `verify/check --config promise` (or another case name) when inspecting a specific case, or run `verify/check --trace CASE RULE` for a step-by-step code-level trace.

## Tell a real bug from a modeling error

1. Read the failing trace via `/statechart` and `verify/check --trace CASE RULE`.
2. Replay the exact sequence of actions against `QueryTracker` in `src/query.rs` (and `CampingApp::spawn_query_task` in `src/app.rs`).
3. If the real Rust code reproduces the bad state, fix the Rust code. Never weaken an invariant in `verify/QueryCoherence.tla` to make a real bug pass.
4. Only change `verify/QueryCoherence.tla` when the model diverged from what the Rust code actually executes as one atomic main-thread step.

## Updating the model after an intentional behavior change

1. Read the diff of every function flagged by `verify/check --drift`.
2. Update `verify/QueryCoherence.tla` so each action matches the new main-thread behavior in `src/query.rs` and `src/app.rs`.
3. Add a `Broken` toggle and `mistake-*` entry in `verify/check` for any new invariant or failure mode.
4. Run `verify/check` and inspect the result with `/statechart`.
5. Run `verify/check --confirm` to record the new fingerprints in `verify/README.md`, update the sync commit SHA in this skill, and commit both alongside the code change.
