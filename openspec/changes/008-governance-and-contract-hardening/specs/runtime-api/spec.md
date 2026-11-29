# Delta Specification: Runtime API (Change 008)

## MODIFIED Requirements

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
