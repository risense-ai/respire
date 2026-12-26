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

Retrieval uses [ModelCalibration](../../apps/core/crates/memory-core/src/search/calibration.rs)
from the active embedder identity, propagated internally without changing wire JSON.
Granite 311M uses a noise floor/full scale of 0.825/0.890, Granite 97M and
other Granite models use 0.815/0.885, M3 and other BGE models use 0.420/0.750,
and BGE Chinese models use 0.450/0.760. Unknown models and test fixtures use
0.20/1.00. Matching trims ASCII case and an optional owner prefix. Cosine at
or below the noise floor contributes zero; above it, the semantic channel is
clamped from (cosine - noise_floor) / (max(pool_max, full_scale_cos) - noise_floor).
The maximum covers the full authorized pool before importance tiers, so a
narrow unrelated pool or a single entry cannot manufacture semantic relevance.

The default hard cosine gate is removed. Explicit cos_min, cos_relative_ratio,
and cos_margin retain absolute, relative-top, and top-minus-median rejection
semantics without an adaptive median floor. Disabled gates return immediately;
ratio-only gates scan linearly, and only margin gates sort the pool.

BM25 preserves its absolute [0, 1] IDF-weighted query coverage from rank.rs;
it is never stretched against the candidate pool and keyword ablation zeros
it even with normalize_ablation=false. Default hybrid fusion retains
lexical_weight=0.50 and semantic_power=1.0. Auxiliary priors remain bounded
by aux_cap_ratio=0.25 with w_sem=0.80. Attention scores cannot exceed the
calibrated base score, so relative heads cannot revive unrelated entries.
MMR uses pool-centered cosine, and
queries without embeddings degrade to lexical admission. Strong lexical
evidence can still retrieve entries below the semantic noise floor.

There is no corpus-wide applyAbstainGate or vocabulary-based abstention:
calibrated semantic evidence, preserved lexical coverage, sim_min, and
recall_min_score determine results. No abstained or abstain_reason fields
are added to the wire schema.

## Local recall

Recall selection always uses local fast scoring and default legacy fusion. Historical quality requests normalize to fast without invoking an external selection provider. Runtime ignores saved recall_mode, recall_api_base, recall_model, and recall_fusion settings. The low-level wire fields and Core configuration schemas remain compatible; their presence does not enable remote recall reranking.

## Failure/compatibility rules

<a id="req-model-001"></a>
### Requirement: [REQ-MODEL-001] Curated catalog and default

The selectable catalog has two families: Granite 311M R2 (quint8_avx2,
recommended default) and BGE-M3 (quantized). Each has one pinned variant.
Omitted variants use that pin independently of CPU, GPU, or NPU choice.
Persisted selections retain their full profiles, including retired families
and variants; reopening a store never replaces its active selection. Both
/v1/models/catalog and /v1/models/active-assets continue reporting its ID,
while the catalog model list stays limited to the two curated families
(see persisted_retired_selections_reopen_and_report_active_assets).
Expose dimensions, context limits, variant IDs, paths,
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
Health, light status, and sync-status projections use owner-published in-memory
catalog snapshots, bypassing SQLite-dependent REST setup and Core generation
resolution. Relevant committed table changes invalidate only the affected
database counts; query-log and feedback writes leave them cached. Namespace
publication invalidates even when a late filesystem error makes its outcome
uncertain. The existing owner loop republishes snapshots; unaffected spaces
retain their counts when an inactive space is unreadable. Failed refreshes
retry at most once every five seconds until authority or data changes. Idle
ticks with a current snapshot and status reads never refresh counts.
Missing snapshots produce unknown health counts or an unavailable
light/sync response, never fabricated zeros. `snapshot_unix` identifies the
count sample. Inference completion is a relaxed atomic, fed only by actual
native runs or validated embedding replies; worker replies and heartbeats
carry evidence without initiating inference.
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
`apps/runtime/scripts/test-inference-health-e2e.mjs` starts a real locked Runtime
in a disposable worktree-local profile and checks authenticated health without
starting Core. With `RSRS_TEST_RUNTIME_BINARY` pointing to the fresh binary,
run the ignored `real_worker_inference_updates_host_atomic_without_status_rpc`
Core SDK test to exercise actual ONNX inference across the worker boundary.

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
