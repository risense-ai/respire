# Core and models

Core computes inference, retrieval, ranking, and classification in memory.
Runtime owns model files, lifecycle admission, indexes on disk, and the serving
selection. A candidate model must not displace a working model before readiness.

## Source of truth

- [Core engine](../../apps/core/crates/memory-core/src/engine.rs),
  [search](../../apps/core/crates/memory-core/src/search.rs), and
  [FFI dispatch](../../apps/core/crates/core-ffi/src/lib.rs) own computation.
- [Model routes](../../apps/runtime/crates/commands/src/runtime_http/v1/models.rs),
  [model actions](../../apps/runtime/crates/commands/src/runtime_http/v1/model_actions.rs),
  and [switch operations](../../apps/runtime/crates/commands/src/runtime_http/v1/operations/model_switch.rs)
  own public selection and lifecycle behavior.
- [Model job ownership](../../apps/runtime/spawn/src/owner_credential/model_job.rs),
  [model progress](../../apps/runtime/crates/commands/src/model_progress.rs), and
  [background worker](../../apps/runtime/crates/commands/src/rpc_worker/parts/index_yield_to_foreground.rs)
  own candidate isolation and scheduling.

The migration baselines are
`git show 4848d1b:openspec/specs/model-lifecycle/spec.md` and
`git show 4848d1b:openspec/specs/architecture-guardrails/spec.md`.
See [Core ABI and SDK boundaries](contracts-and-sdks.md) for caller ownership.

## Runtime paths

Catalog reads project the serving selection without opening a second library or
running inference. Download operations populate and verify candidate assets.
Probe performs a load and inference check for the selected model/variant/engine.
Switch preparation builds a candidate index while incumbent retrieval continues;
commit changes serving authority only after readiness. Cancellation and failures
must leave a usable incumbent and clean only verified candidate resources.

The [Core host adapter](../../apps/runtime/crates/core-sdk/src/profiles.rs)
passes explicit model inputs across the ABI. Core must not discover model paths,
open SQLite, access keyrings, or perform production filesystem/network I/O.
Inference errors preserve their cause across the ABI rather than becoming empty
successful results (`inference_error_keeps_the_underlying_cause_in_the_abi_response`).

Retrieval scoring in `rerank.rs` is model-agnostic: `resolve_cos_gate` applies no
absolute or median cosine gate on the default path (an explicit `cos_min`,
`cos_margin`, or `cos_relative_ratio` keeps its documented rejection semantics
and runs only the absolute/ratio/margin primitives — no median adaptation).
Semantic and lexical channels are min-max normalized over the whole authorized
candidate pool (`(value - min) / (max - min)` when the semantic span
`max - min > 1e-6` and the lexical span `max - min >= 1e-12`, with a
constant semantic channel mapping to all zeros as in respire 3.0 `semantic.go
minMax` while a constant lexical channel keeps its absolute calibrated value),
default hybrid fusion uses `lexical_weight = 0.50` with `semantic_power = 1.0`,
and auxiliary priors (`recency`, `hot`, `tree_axis`) are bounded tie-breakers
(`aux_cap_ratio = 0.25`, `w_sem = 0.80`), MMR deduplication uses pool-centered
cosine (`centered_cosine`) to prevent high-baseline anisotropy false-kills, and
queries without embeddings degrade cleanly to BM25 lexical admission.

Two respire 3.0 retrieval behaviors are NOT implemented here (differences from
3.0, stated explicitly rather than claimed as alignment):

- **No model-specific min-cos floor.** respire 3.0 `runtime/server/semantic.go
  applySemanticMinCos` zeroes the semantic channel for every doc whose raw
  cosine falls below a per-model floor (`RESPIRE3_SEMANTIC_MIN_COS`, default
  0.84 for `granite-311m-r2`, 0/off for unknown models) while keeping the entry
  reachable via its BM25 half. 2.0 has no such floor: admission relies on
  `sim_min` / `recall_min_score` and the lexical channel instead.
- **No abstain gate.** respire 3.0 `applyAbstainGate` (default on,
  `RESPIRE3_ABSTAIN_GATE=0/off` disables) empties the result set with an
  `abstained` + `abstain_reason` when a question's content lies wholly outside
  the corpus vocabulary. 2.0 has no abstain gate: an out-of-vocabulary query
  may return low-score noise, bounded by `sim_min` / `recall_min_score`.

## Failure/compatibility rules

<a id="req-model-001"></a>
### Requirement: [REQ-MODEL-001] Curated catalog and default

The selectable catalog has four families: `granite-311m-r2`, `granite-97m-r2`,
`m3`, and `bge-base-zh-v1.5`. Their ONNX inventories contain two, two, eight,
and eight variants. Expose dimensions, context limits, variant IDs, paths,
known sizes, companions, recommendation, and verification/install/active state.
The initial recommendation is `granite-311m-r2` with `quint8_avx2`.

Clients obtain catalog metadata from Runtime rather than adding independent
selectable inventories. A historical active selection can still be reported
without becoming a new selectable family. Verify wire fields against the
[catalog fixture](../../contracts/runtime-api/fixtures/model-catalog-response.json)
and the [projection test](../../apps/runtime/crates/commands/src/runtime_http/v1/models_tests.rs)
(`catalog_projects_only_verified_engine_and_public_fields`). Client2 also checks
`curated catalog uses the Granite default and shows a legacy selection read-only`.

<a id="req-model-002"></a>
### Requirement: [REQ-MODEL-002] Probe before enable

`POST /v1/models/probe` must verify the exact non-active ONNX combination before
`POST /v1/models/switch` or resume accepts it. Reject unprobed candidates with
`409 probe_required`; preserve the incumbent model while building the shadow
index. Pending status identifies target model, variant, and engine. A probe for
another combination does not authorize this switch
(`authenticated_probe_and_delete_enforce_contract_and_fail_closed`,
`switch_uses_serving_store_and_rolls_back`).

Download and switch accept a variant, defaulting only when omitted. Mirror
configuration is persisted through host config. The automatic mirror policy may
use the pinned Granite release and proxy before Hugging Face; an explicit custom
mirror uses its configured origin. Download routing and probe outcomes remain
separate from permission to activate.

<a id="req-model-003"></a>
### Requirement: [REQ-MODEL-003] Online verification and safe deletion

Download and cold-load verification perform at most one full-file streaming
SHA-256 pass. CPU-owned profiles do not require redundant `.onnx` files beside
`.ort`. Downloads, configuration, and inactive uninstall must not stop Runtime
or write `Paused`.

`POST /v1/models/delete` rejects active assets with `409 active_model` and
in-flight assets with `409 operation_in_progress`. Resolve actual active paths
through `GET /v1/models/active-assets` before removing verified inactive files;
engine selection alone does not prove a shared path is safe to delete
(`selection_conflicts_protect_active_variant_and_shared_paths`,
`authenticated_probe_and_delete_enforce_contract_and_fail_closed`). The
[removal implementation](../../apps/runtime/crates/commands/src/model_removal.rs)
must retain ownership and path checks.

<a id="req-model-004"></a>
### Requirement: [REQ-MODEL-004] Shadow switch isolation and cleanup

`ModelJobRoot` separates `scratch/` from `index/`. Point candidate temporary and
cache variables (`TEMP`, `TMP`, `TMPDIR`, `LOCALAPPDATA`, `APPDATA`, and applicable
`XDG_*`) at managed scratch. After `commit(true)`, cleanup failure is diagnostic;
it cannot roll back an activated serving selection.

Reclaim verified dead `.model-switch-slot-0` through `.model-switch-slot-3`,
including legacy jobs. Inspect owner, identity, type, and native permissions
before unlinking; never follow symlinks or reparse points, recurse into `index/`,
or remove an unverified/nonempty index. Preserve index hardlink aliases, live
slots, device nodes, and unexpected slot-level entries. Use safe verified entries
even when a sibling remains unremovable; record partial sweeps and retained slots
(`reclaims_all_four_dead_slots_with_legacy_worker_files`,
`malformed_index_and_its_hardlink_alias_are_preserved`,
`reclaim_preserves_broken_slots_and_uses_healthy_slots`).

On Unix, retain other-writable directories and reject differing mount IDs when
available. On Windows, handle-based cleanup permits verified explicit DACLs for
shader caches, but preserves read-only files. Keep diagnostics such as
`retained_switch_slots`, skipped counts, and inspection errors visible without
forcing an index-status read to scan disk. Cancellation remains a stopped
operation, not a generic failure (`cancelled_shadow_switch_preserves_operation_stopped`).

<a id="req-model-005"></a>
### Requirement: [REQ-MODEL-005] Quiet idle and cooperative background work

Read-only status, revision, context, doctor, query-log, and model inspection must
not call `kick_index` (`readonly_inspection_rpcs_do_not_kick_background_indexing`).
Routine diary readiness checks use fail-closed SQL/metadata in `diary::index_missing`,
not repeated on-disk artifact hashing. Incremental rebuilding skips unchanged
sources and no-op prune transactions.

While foreground model work holds admission, routine indexing stays in
`waiting_model`, including past 1800 seconds. Clear stale errors when reentering
`waiting_model` or `running`. The worker's separate timeout for waiting without
live foreground activity still exists; do not describe all waits as unbounded
(`model_progress_foreground_activity_resets_the_background_wait_timeout`).

Default background CPU threads are `(cores / 2).clamp(1, 6)`, with explicit
`RSRS_INTRA_THREADS` overrides in `1..=16`; foreground inference remains single
threaded; [the inference policy](../../apps/runtime/crates/core-sdk/src/inference_policy.rs)
resolves this host configuration. Candidate diary resume checks cancellation before source reads/hashes,
reuses complete matching-version artifacts, and rebuilds changed or incomplete
sources. Preserve required `core_sdk::index_ready` checks. Structured progress
and terminal field clearing follow [the SSE contract](runtime-http-and-lan.md#asynchronous-operations-and-sse).

## Local verification

Run from the repository root. Real inference requires compatible native libraries
and provisioned weights; fixture-only results are not hardware acceptance.
Route parity additionally needs the TypeScript SDK dependencies and Rust build
prerequisites described in [HTTP verification](runtime-http-and-lan.md#local-verification).

```powershell
node scripts/check-core-dependencies.mjs
make check
node apps/runtime/scripts/test-v1-route-parity.mjs
cargo test --locked --manifest-path apps/core/Cargo.toml -p respire_core_ffi inference_error_keeps_the_underlying_cause_in_the_abi_response
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands authenticated_probe_and_delete_enforce_contract_and_fail_closed
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands switch_uses_serving_store_and_rolls_back
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_spawn owner_credential::model_job
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands readonly_inspection_rpcs_do_not_kick_background_indexing
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands model_progress_foreground_activity_resets_the_background_wait_timeout
```

For compiled download, switch, rollback, and delete acceptance, follow the
[E2E harness instructions](../../test-cases/README.md). The
[Runtime guards](../../apps/runtime/crates/commands/src/guard_tests.rs) enforce
code boundaries; passing them does not prove real inference or hardware behavior.
