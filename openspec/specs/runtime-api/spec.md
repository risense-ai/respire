# Runtime OpenAPI 3.1 & Transition Contract

## Requirements

### Requirement: OpenAPI 3.1 as Sole Runtime External Contract
[`contracts/runtime-api/openapi.yaml`](../../../contracts/runtime-api/openapi.yaml) MUST serve as the sole machine-readable source of truth for `apps/runtime` HTTP REST and SSE APIs. Typed client SDKs (`packages/runtime-sdk-{rs,go,ts}`) MUST be generated from it. Hand-written duplicate DTOs across apps are forbidden.

#### Scenario: Adding or modifying a Runtime API field
- **GIVEN** a Change requires a new Runtime request parameter or response field
- **WHEN** an Implementer opens a PR
- **THEN** the PR MUST update `openapi.yaml`, regenerate affected SDKs, and pass `oasdiff breaking` + route-parity checks before merge

### Requirement: Async Operations & SSE Streams Replace High-Frequency Polling
Long-running operations (model downloads, index rebuilds, hot-switching, full sync) MUST return `202 Accepted` with an `operation_id`, stream progress and terminal states via `GET /v1/operations/{id}/events` (`text/event-stream`), and support cooperative cancellation via `DELETE /v1/operations/{id}`.

`OperationStatus` SHALL expose optional `phase` (string), `done` (non-negative integer), and `total` (non-negative integer) fields identically in status reads and SSE payloads, without changing required fields. An absent `total` MUST mean unknown work, while `total: 0` MUST mean known empty work. During `switch-diary`, `done` counts processed fragments; `message` MUST remain human-readable display text rather than a machine-readable progress protocol. Completed, failed, and cancelled snapshots MUST omit `phase`, `done`, and `total` so stale counts cannot leak into subsequent tasks.

Runtime MUST publish the initial `switch-diary` frame (`done: 0`, no `total`), the first processed fragment (`done: 1`), every phase change, and the exact final known count (`done: N`, `total: N`, including zero). Subsequent unknown-total diary progress publishes MUST occur at most once per 100 ms per operation. This throttle MUST affect only intermediate SSE publication; cancellation checks and `model_progress::switch_checkpoint` MUST run for every progress callback without throttling.

#### Scenario: Client2 tracks model switch progress via SSE
- **GIVEN** Client2 submits `POST /v1/models/switch` and receives `202 Accepted` with `operation_id`
- **WHEN** Client2 subscribes to `/v1/operations/{id}/events`
- **THEN** Runtime SHALL emit structured `phase`/`done`/`total` in throttled `progress` events followed by `completed`, `failed` (with RFC 9457 `ProblemDetails`), or `cancelled`, without requiring `/api/state` full-state polling; Client2 Models SHALL consume these fields directly without parsing `message` with regular expressions

#### Scenario: Unknown-total diary bursts retain exact final progress and cancellation
- **GIVEN** a model switch emits `switch-diary` callbacks for a burst of fragments before the total is known
- **WHEN** Runtime publishes SSE progress while continuing cancellation and watchdog checks on every callback
- **THEN** the initial and first-fragment frames are delivered, subsequent unknown-total frames are at least 100 ms apart, phase changes and the final `done: N, total: N` frame bypass throttling, and terminal snapshots omit all three structured fields

#### Scenario: Resume reuses complete candidate diary sources without delaying cancellation
- **GIVEN** a resumed candidate switch has unchanged source versions and complete valid committed diary artifacts
- **WHEN** Runtime rebuilds the candidate diary index
- **THEN** Runtime MUST check cancellation before reading or hashing each source, reuse verified complete sources without redundant decryption or per-fragment lookups, preserve required `core_sdk::index_ready` checks, rebuild changed or incomplete sources, and report exact final counts without changing incumbent serving state before readiness

### Requirement: Capability Negotiation & Legacy JSON-RPC Transition
Runtime MUST advertise supported flags via `capabilities` on `GET /v1/health` (and legacy health endpoints); clients MUST branch solely on `capabilities`, NEVER on version strings, while the frozen legacy JSON-RPC shim continues sharing the single domain core during transition.

#### Scenario: Modern client connects to an older Runtime
- **GIVEN** a modern CLI or Client2 connects to a legacy Runtime that omits `openapi.v1` in `capabilities`
- **WHEN** the client probes health and capabilities
- **THEN** the client MUST NOT crash on version parsing, SHALL fall back to legacy compatible endpoints for simple operations, and SHALL prompt to upgrade Runtime for heavy transactions missing `host.transactions.v1`

#### Scenario: Legacy plugin calls frozen JSON-RPC or existing CLI flags against new Runtime
- **GIVEN** an un-upgraded plugin invoking legacy `/rpc` (`runtime.status`, `model.switch`, `cli.exec`) or existing `rsrs` CLI / `rsrs mcp` commands
- **WHEN** the user upgrades to the new `-dev` or stable `apps/runtime` and `apps/cli`
- **THEN** all existing legacy `/rpc` methods, CLI flags/JSON output contracts, and MCP tool signatures SHALL continue succeeding over the shared domain core without breaking existing integrations

### Requirement: HTTP OpenAPI & MCP Transport for Plugins (No Windows CLI Arg Passing)
Plugins and external integrations MUST communicate with Runtime over local OpenAPI HTTP JSON bodies or `rsrs mcp` stdio rather than passing large business payloads on CLI command lines.

#### Scenario: Plugin stores a 100 KB+ UTF-8 payload on Windows
- **GIVEN** a plugin running on Windows submits > 64 KB of nested UTF-8 text and metadata
- **WHEN** it calls `POST /v1/memories` or the equivalent `rsrs mcp` tool
- **THEN** Runtime SHALL persist and recall the full unmodified payload with zero `CreateProcess` truncation or quoting errors

### Requirement: Curated Four-Model Catalog and Full ONNX Variant Metadata
The Runtime SHALL offer only `granite-311m-r2`, `granite-97m-r2`, `m3`, and `bge-base-zh-v1.5` for selection. It MUST advertise the full ONNX inventory with dimensions, context limits, variant IDs, paths, known byte sizes, companion files, and recommendation, verification, installation, and active state. It MUST recommend `granite-311m-r2` with `quint8_avx2` as the initial default.

#### Scenario: Inspect a fresh catalog
- **GIVEN** a fresh Runtime catalog
- **WHEN** a client requests `GET /v1/models/catalog`
- **THEN** the response lists four families with variant counts of two, two, eight, and eight, and recommends `granite-311m-r2` with `quint8_avx2`

### Requirement: Variant Selection and Download Mirror
The Runtime MUST accept a variant on `POST /v1/models/downloads` and `POST /v1/models/switch`. Omitted variants use the catalog default. Downloads MUST accept mirror presets and a custom URL. In default `auto` mode, Runtime, Client2, and CLI MAY fetch the pinned default `granite-311m-r2` (`quint8_avx2`) weights and tokenizer from `risense-ai/respire` Releases (`model-granite-311m-r2-quint8-avx2-v1`) and `gh-proxy.com` before falling back to Hugging Face mirrors, while explicit custom mirrors use only the configured origin. Static `model-bge-m3-ort-v1` assets and component release lookups MUST resolve from `risense-ai/respire` Releases. `PATCH /v1/host/config` MUST persist `model_mirror`. Enabling a non-active ONNX candidate MUST reject unprobed combinations with `HTTP 409 probe_required` across switch and resume paths until a matching load and inference probe passes, and MUST build a shadow index before switching serving state while keeping incumbent serving online.

Pending switch status MUST expose the target model, variant, and engine. Runtime MUST clean up candidate job scratch after the activation commit and MUST release or safely reclaim candidate slots across retries and cancellations.

#### Scenario: Download and enable a variant
- **GIVEN** a client has saved a custom mirror with `PATCH /v1/host/config`
- **WHEN** the client downloads a variant through `POST /v1/models/downloads`, passes `POST /v1/models/probe`, and enables it with `POST /v1/models/switch`
- **THEN** the download uses the selected mirror, unprobed switching returns HTTP 409 (`probe_required`), and the serving model changes only after the shadow index is ready while incumbent reads/writes remain available

### Requirement: Non-Destructive Candidate Model Probe
`POST /v1/models/probe` MUST load installed candidate weights and run sample inference on the requested engine without changing the serving model, index, or installed weights, recording the verified candidate identity for switch/resume admission. The result MUST include provider, timing, dimensions, L2 norm, and copyable diagnostics. Invalid selections MUST return HTTP 400 and missing weights MUST return HTTP 404.

#### Scenario: Probe installed weights
- **GIVEN** the candidate variant is installed
- **WHEN** a client probes it on CPU
- **THEN** the response reports load and inference metrics and serving state remains unchanged

### Requirement: Safe Non-Active Model Weight Deletion
`POST /v1/models/delete` MUST remove only downloaded, non-active weights. It MUST return HTTP 409 (`active_model` or `operation_in_progress`) for active weights or weights targeted by a running `model_download` or `model_switch` operation. If the request omits the variant, any running download or switch targeting the model MUST block deletion. It MUST return HTTP 404 for missing weights and HTTP 400 for an invalid model, variant, or unmanaged path.

#### Scenario: Protect active weights
- **GIVEN** one active variant and one installed non-active variant
- **WHEN** a client requests deletion of each variant
- **THEN** Runtime rejects active deletion with HTTP 409 (`active_model`) and reports the removed paths for the non-active variant on HTTP 200

#### Scenario: Protect in-flight weights
- **GIVEN** a download or switch targeting a candidate variant is running
- **WHEN** a client requests deletion of that variant or omits the variant for that model
- **THEN** Runtime returns HTTP 409 with `operation_in_progress` until the operation ends, after which normal deletion rules apply

### Requirement: Complete OpenAPI v1 Model Probe and Deletion Route Parity
Runtime HTTP v1 MUST expose live `POST /v1/models/probe` (`probeModel`) and `POST /v1/models/delete` (`deleteModelWeight`) routes conforming to `contracts/runtime-api/openapi.yaml`, and `apps/runtime/scripts/v1-reviewed-route-gaps.json` MUST remain `[]`.

#### Scenario: Live HTTP v1 route parity reaches 46/46 with zero reviewed gaps
- **GIVEN** `contracts/runtime-api/openapi.yaml` defines 46 HTTP v1 endpoints including `POST /v1/models/probe` and `POST /v1/models/delete`
- **WHEN** `apps/runtime/scripts/test-v1-route-parity.mjs` compares exported Axum descriptors against OpenAPI 3.1
- **THEN** all 46 methods are registered and verified missing gap count equals zero.

#### Scenario: Probing or deleting missing, active, or busy weights fails safely
- **GIVEN** a running Runtime v1 router with an unlocked store
- **WHEN** a client requests `POST /v1/models/probe` on uninstalled weights or `POST /v1/models/delete` on missing, active, or reserved weights
- **THEN** Runtime returns HTTP 404 RFC 9457 Problem JSON for missing files and HTTP 409 for active or busy model weights without mutating active assets.
