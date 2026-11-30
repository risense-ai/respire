# Model Lifecycle, Catalog, Probe & Shadow Switch

## Requirements

### Requirement: [REQ-MODEL-001] Curated Four-Model Catalog and Default Recommendation
Runtime MUST expose the curated four-family ONNX catalog (`granite-311m-r2`, `granite-97m-r2`, `m3`, `bge-base-zh-v1.5`) via `GET /v1/models/catalog` with variant inventory, byte sizes, companion paths, and `granite-311m-r2` (`quint8_avx2`) as the initial recommended default. Clients MUST discover models dynamically without hardcoded catalogs.

#### Scenario: Clients read the canonical catalog
- **GIVEN** a running Runtime serving `GET /v1/models/catalog`
- **WHEN** CLI or Client2 lists available models and variants
- **THEN** all four curated families and their verification/installation states are returned directly from Runtime.

### Requirement: [REQ-MODEL-002] Probe-Before-Enable Switch Admission
Runtime MUST require a passing `POST /v1/models/probe` verification for any non-active ONNX candidate before admitting `POST /v1/models/switch` or switch resume, returning `HTTP 409 probe_required` otherwise, while keeping incumbent serving online during shadow index builds.

#### Scenario: Switching to an unprobed installed variant fails closed
- **GIVEN** an installed non-active model variant that has not passed `POST /v1/models/probe`
- **WHEN** a client requests `POST /v1/models/switch`
- **THEN** Runtime rejects the request with `HTTP 409` (`probe_required`) and leaves the active model serving unchanged.

### Requirement: [REQ-MODEL-003] Single-Pass Streaming Verification & Safe Non-Active Deletion
Model downloads and cold loads MUST perform at most one full-file streaming SHA-256 pass and MUST NOT stop Runtime or write `Paused`. `POST /v1/models/delete` MUST reject active or in-flight weights with `HTTP 409` (`active_model` or `operation_in_progress`) and remove only verified non-active weights.

#### Scenario: Deleting active or busy model weights is rejected
- **GIVEN** an active model variant or a variant targeted by a running download or switch
- **WHEN** a client submits `POST /v1/models/delete`
- **THEN** Runtime returns `HTTP 409` and preserves all active and in-flight files.

### Requirement: [REQ-MODEL-004] Shadow Switch Scratch Isolation & Dead Slot Reclamation
Runtime MUST direct candidate worker temporary/cache paths into a managed `scratch/` directory under `ModelJobRoot`, reclaim verified dead `.model-switch-slot-0` through `.model-switch-slot-3` slots without sweeping `index/` or traversing symlinks/reparse points, and clean verified `scratch/` only after activation `commit(true)` without rolling back an activated switch if cleanup fails.

#### Scenario: Dead slot reclamation preserves live and unknown files
- **GIVEN** dead and live switch slots alongside unknown files outside `scratch/`
- **WHEN** Runtime allocates a candidate slot for a new switch
- **THEN** verified dead slots are reclaimed safely while live slots, `index/` contents, and unknown files remain untouched.

### Requirement: [REQ-MODEL-005] Quiet-Idle Polling & Non-Blocking Background Indexing Wait
Read-only status and inspection RPCs MUST NOT wake background indexing. Routine background indexing MUST remain in `waiting_model` while a non-background model operation holds it (including beyond 1800 seconds), clear stale indexing errors on re-entry to `waiting_model` or `running`, and bound default background CPU threads to `(cores / 2).clamp(1, 6)`.

#### Scenario: Background indexing waits across a long model operation
- **GIVEN** routine background indexing with a prior stale error while a model switch runs past 1800 seconds
- **WHEN** background indexing re-enters `waiting_model` and later `running`
- **THEN** it stays in `waiting_model` without timing out and clears stale errors on transition.
