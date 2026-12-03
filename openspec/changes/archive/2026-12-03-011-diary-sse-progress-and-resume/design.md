# Diary SSE Progress and Resume Design

## Contract and Progress Semantics

The [OpenAPI contract](../../../contracts/runtime-api/openapi.yaml) remains authoritative. `OperationStatus` gains only optional `phase: string`, `done: integer >= 0`, and `total: integer >= 0`; its required fields remain `operation_id`, `kind`, and `state`. Status snapshots and SSE event data SHALL agree. Existing `progress_percent`, `message`, and `error` behavior remains compatible.

`phase` identifies work such as `switch-index` or `switch-diary`. During `switch-diary`, `done` counts processed fragments, not sources. Omit `total` until the actual total is known; zero is a known empty workload. Do not infer a denominator from messages or the operation percentage. The final diary progress frame MUST carry `done: N, total: N`, including zero. A following completed, failed, or cancelled snapshot MUST omit all three fields. Phase transitions MUST replace prior phase counts instead of retaining stale totals.

`POST /v1/models/switch` continues returning `202 Accepted`. `GET /v1/operations/{operationId}` and `GET /v1/operations/{operationId}/events` expose the same structured snapshot; `DELETE /v1/operations/{operationId}` retains cooperative cancellation. Event names stay `progress`, `completed`, `failed`, and `cancelled`. `message` remains display text; changing its wording MUST NOT change client progress behavior.

## Per-Operation SSE Throttle

The publication decision belongs to the model-switch progress callback in `PendingSwitch::prepare` in [prepare.rs](../../../apps/runtime/crates/commands/src/runtime_http/v1/operations/model_switch/prepare.rs). Track publication time per operation using a monotonic clock.

- Always publish phase changes, initial diary `done: 0` with unknown total, and first-fragment `done: 1`.
- Publish subsequent unknown-total diary frames at most once per 100 ms, measured from the last published unknown-total frame. The initial and first-fragment frames are explicit exceptions.
- Always publish callbacks with a known total, including the exact final count and empty `0`/`0` frame, even within the throttle interval.
- Never throttle cancellation checks or `model_progress::switch_checkpoint`; perform them on every callback before deciding whether to publish SSE. Operation terminal transitions bypass the throttle.

The throttle reduces SSE revisions, not source processing or cancellation responsiveness. It MUST NOT introduce sleeps, fragment caps, guessed totals, or dropped terminal results. Known-total `switch-index` handling and ordinary background diary indexing remain unchanged.

## Candidate Resume and Test Isolation

In [diary_candidate.rs](../../../apps/runtime/crates/app/src/diary_candidate.rs), check cancellation before hashing or reading each source. A source MAY bypass decryption and per-fragment artifact queries only after verifying its unchanged stored version and complete valid committed artifacts. Changed, incomplete, or invalid sources MUST follow the rebuild path; unreadable or unparseable state MUST surface an error rather than appear complete. Preserve required `core_sdk::index_ready` verification, exact final counts, and incumbent serving state until candidate readiness. Do not change authoritative schema, encryption, or persisted artifact formats.

The test-only `DIARY_PROGRESS_GATE` in [state.rs](../../../apps/runtime/crates/commands/src/runtime_http/v1/operations/state.rs) MUST be keyed by `operation_id`. Each job can consume only its own receiver, and RAII cleanup MUST remove its own entry. This affects test coordination only, with no production gate or new API.

## Client2 and Prototype Parity

Client2 Models SHALL read `phase`, `done`, and `total` directly in its progress listener and Models rendering code. Unknown-total diary progress displays the phase and `N processed`; known totals display `N / T`, including `0 / 0`. Missing structured fields keep the existing generic percentage display. The operation percentage may remain visible, but MUST NOT be derived from an unknown fragment total. Terminal snapshots clear current structured phase/count display. Historical activity entries MAY retain earlier counts.

The active model card MUST retain the serving model while the task card and live shadow region show the candidate identity and structured counts. Independent retrieval-index errors and background indexing MUST retain their existing behavior. Client2 MUST NOT parse `message` with a regex or use it to select the progress branch.

The [fixture](../../../prototypes/mock-api/fixture.js) retains its deterministic four-tick lifecycle. Model-switch snapshots demonstrate a known-total index phase, unknown-total diary work, a final known diary count, and cleared terminal fields. The `shadow-indexing` seed starts with structured unknown-total diary work. The [screens](../../../prototypes/pages/screens.js) render counts in the task status, activity log, and live shadow label. Existing HTTP and file-preview transports share these snapshots; the fixture does not simulate a large-library throttle or a real resumed index.

## Delivery Boundary and Verification

Wave 1 edits only Resource files and runs the existing mock suite plus governance gates. It MUST NOT change product code, generated SDKs, test files, Issue state, or Git history. A small ephemeral assertion check MAY validate the new fixture and rendering branches without adding a test file.

After Maintainer approval and the Resource-first commit, the implementation wave MUST update Runtime, regenerate affected SDKs from OpenAPI, migrate Client2 consumers, add the Issue's regression coverage, and obtain an independent read-only verdict. Runtime throttle burst tests, operation-scoped test isolation, resume efficiency/cancellation tests, generated SDK tests, and Client2 tests are product acceptance, not Wave 1 completion claims.
