## MODIFIED Requirements

### Requirement: Async Operations & SSE Streams Replace High-Frequency Polling

Long-running operations MUST return `202 Accepted` with `operation_id`, expose status via `GET /v1/operations/{operationId}`, stream `OperationStatus` through `GET /v1/operations/{operationId}/events`, and support cooperative cancellation via `DELETE /v1/operations/{operationId}`. Model switches continue to start with `POST /v1/models/switch`. No new route or required field is introduced in the [OpenAPI contract](../../../../../contracts/runtime-api/openapi.yaml).

`OperationStatus` SHALL provide optional `phase` (string), `done` (non-negative integer), and `total` (non-negative integer), identically in status and SSE payloads. During `switch-diary`, `done` counts processed fragments. An omitted total means unknown work; zero means known empty work. `message` MUST remain human-readable text rather than a machine-readable protocol. Completed, failed, and cancelled snapshots MUST omit all three structured fields.

Runtime MUST publish initial unknown-total `done: 0`, first-fragment `done: 1`, every phase change, all known-total callbacks, and the exact final diary `done: N, total: N`, including zero. Subsequent unknown-total diary SSE publishes MUST be spaced by at least 100 ms per operation. Cancellation and `model_progress::switch_checkpoint` MUST run on every callback without throttling. Terminal transitions MUST bypass throttling.

#### Scenario: Client2 tracks model switch progress via SSE

- **GIVEN** Client2 starts a model switch and receives its operation ID
- **WHEN** Client2 subscribes to the operation event stream
- **THEN** Runtime SHALL emit structured progress with throttled unknown-total diary updates and a completed, failed, or cancelled terminal snapshot, while Client2 consumes fields directly without message regex parsing or full-state polling

#### Scenario: A burst preserves meaningful frames without flooding SSE

- **GIVEN** a switch processes many diary fragments with no known total
- **WHEN** callbacks arrive faster than 100 ms apart
- **THEN** Runtime MUST retain initial and first-fragment frames, space later unknown-total frames by at least 100 ms, deliver phase changes and exact final known counts immediately, and run cancellation/watchdog checkpoints on every callback

#### Scenario: Empty diary progress and terminal cleanup are unambiguous

- **GIVEN** a switch has no diary fragments or has reported its exact final count
- **WHEN** Runtime publishes the final diary frame and then completes, fails, or is cancelled
- **THEN** the diary frame MUST carry exact counts including `done: 0, total: 0` for empty work, and terminal status reads and SSE data MUST omit `phase`, `done`, and `total`

#### Scenario: Resume reuses complete candidate diary sources without delaying cancellation

- **GIVEN** a resumed candidate switch has unchanged source versions and complete valid committed diary artifacts
- **WHEN** Runtime rebuilds the candidate diary index
- **THEN** Runtime MUST check cancellation before reading or hashing each source, reuse verified complete sources without redundant decryption or per-fragment lookups, preserve required `core_sdk::index_ready` checks, rebuild changed or incomplete sources, and report exact final counts without changing incumbent serving state before readiness

#### Scenario: Test-only diary progress gates remain operation-scoped

- **GIVEN** two concurrent model-switch tests register diary progress gates
- **WHEN** either operation reaches its diary progress callback or its gate owner is dropped
- **THEN** the test gate MUST be selected and consumed only by its matching operation ID, and RAII cleanup MUST remove only that operation's gate entry
