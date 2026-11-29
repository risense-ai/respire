# Delta Specification: Client2 Prototypes & Frontend Budgets (Change 008)

## ADDED Requirements

### Requirement: Automated Frontend Asset Budgets and 16-Page Prototype Parity
`apps/client2/scripts/test-prototype-and-budget.mjs` MUST execute inside `apps/client2/scripts/run-frontend-ci.mjs` to enforce static `.js`/`.css`/`.html`/per-file byte budgets, 16-page `prototypes/pages/`-to-Client2 view parity, shared fluid scaling tokens, and zero OpenAPI route gaps.

#### Scenario: Unbounded frontend bundle growth or missing page parity fails Client2 CI
- **GIVEN** the Client2 frontend asset tree, `prototypes/pages/`, `prototypes/tokens/tokens.css`, and `apps/runtime/scripts/v1-reviewed-route-gaps.json`
- **WHEN** `apps/client2/scripts/run-frontend-ci.mjs` runs `apps/client2/scripts/test-prototype-and-budget.mjs`
- **THEN** the check verifies every budget ceiling, all 16 canonical pages, fluid root typography scaling parity, and an empty route-gap list.
