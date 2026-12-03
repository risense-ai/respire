# Tasks: Change 011 - Diary SSE Progress and Resume

## Wave 1: Resource Artifacts Only

- [x] Author proposal, design, and Runtime/desktop delta specs with explicit surfaces and valid existing route references.
- [x] Add optional `OperationStatus.phase`, `done`, and `total` without changing required fields in OpenAPI 3.1.
- [x] Update canonical Runtime and desktop requirements for structured counts, unknown-total throttling, direct Client2 consumption, and terminal cleanup.
- [x] Align model-switch fixture ticks, the shadow-indexing seed, and prototype rendering with structured progress.
- [x] Run `node process/scripts/validate-openspec.mjs`.
- [x] Run `node scripts/check-guardrails.mjs`.
- [x] Run `node scripts/check-feature-inventory.mjs`.
- [x] Run `node --test prototypes/mock-api/*.test.mjs` (75 passed, zero failed or skipped).
- [x] Inspect the final diff for allowed-path scope, English-only text, valid links, and preserved file formats.
- [x] Obtain an independent read-only verification of Resource parity (PASS; legacy shadow visibility advisory resolved and independently rechecked).

Ephemeral assertions passed for optional schema fields, non-negative counts, known/unknown/zero rendering, completed/failed/cancelled cleanup, status/SSE snapshot parity, and live Models updates independent of message wording. Scope checks confirmed exactly ten allowed Resource files, unchanged Git index, preserved UTF-8 without BOM and LF, zero CJK, file caps, and no source line anchors. Browser visual acceptance and product throttle/resume behavior remain untested in this Resource-only wave.

## Approval and Mode A Handoff

- [x] Obtain Maintainer approval of this Change and Issue #168 label `spec:approved`.
- [x] Commit Resource artifacts first before any product edits. This is a later authorized step; Wave 1 MUST NOT commit or push.

## Later Implementation Wave: Completed via #181 (`d5467ed`, Fixes #168)

- [x] Populate structured Runtime snapshots and clear phase/count fields on terminal transitions.
- [x] Throttle unknown-total diary SSE publication per operation to 100 ms while retaining initial, first-fragment, phase-change, known-total, and terminal frames.
- [x] Keep cancellation and `model_progress::switch_checkpoint` unthrottled; test burst revision bounds and exact final counts.
- [x] Scope `DIARY_PROGRESS_GATE` by operation ID with RAII cleanup and verify independent operations cannot consume each other's gate.
- [x] Reuse unchanged complete candidate diary sources on resume without redundant decryption or per-fragment queries; preserve cancellation before source reads/hashes and required readiness checks.
- [x] Regenerate affected SDKs from OpenAPI and update Client2 Models/listener consumers to remove message regex parsing.
- [x] Run Runtime operation/model-switch tests, diary candidate resume tests, affected SDK tests, and Client2 operation/Models tests with concrete evidence.
- [x] Run governance, sync-alignment, route parity, and non-breaking contract checks for the atomic implementation PR.
- [x] Obtain independent product verification before completing Issue #168.
