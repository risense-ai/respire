# Prototypes, E2E Suite & Visual UI Preview

## Requirements

### Requirement: High-Fidelity HTML Prototypes as UI Truth Source
Every new desktop screen or major interaction redesign MUST provide offline-interactive HTML prototypes under `prototypes/pages/` wired to deterministic `prototypes/mock-api/` scenarios before frontend implementation begins.

#### Scenario: Reviewing a redesigned Models page
- **GIVEN** an OpenSpec Change proposes modifying the Client2 Models page
- **WHEN** Maintainer opens `prototypes/pages/models.html` in a browser
- **THEN** the prototype SHALL interactively demonstrate downloading, SSE progress, failed rollback, and online uninstall states

### Requirement: Out-of-Repo Black-Box E2E & Windows Regression Suite
`test-cases/` MUST verify compiled `apps/runtime`, `apps/cli`, `apps/client2`, and plugin HTTP/MCP workflows as black-box tests, including Windows-specific edge cases.

#### Scenario: Windows large UTF-8 plugin payload regression
- **GIVEN** compiled `rsrs-runtime` and `rsrs` binaries running on Windows
- **WHEN** `test-cases/plugin-rpc` submits a 100 KB+ UTF-8 JSON payload (loaded from isolated i18n fixtures) over HTTP and `rsrs mcp`
- **THEN** the payload MUST persist and recall completely with zero CLI truncation or encoding corruption

#### Scenario: Legacy 1.x SQLite database & legacy plugin backward-compatibility regression
- **GIVEN** sanitized real 1.x SQLite `.db` fixtures under `test-cases/fixtures/db/` (containing encrypted memories, pending `sync_outbox` rows, `review_history`, `access_grants`, and `query_log`) alongside Golden Crypto Vault `v1`–`v4` super-password vectors (`test-cases/fixtures/crypto/`) and legacy `/rpc` + `rsrs` CLI test scripts
- **WHEN** `test-cases/` launches the newly compiled `rsrs-runtime` and `rsrs` binaries against copies of those legacy `.db` and Vault fixtures
- **THEN** Runtime SHALL back up and migrate each database losslessly with zero row/sync loss, unlock Vault `v1`–`v4` repositories and decrypt legacy ciphertexts using the original super passwords, succeed on idempotent restart, and serve all existing legacy `/rpc`, CLI/TUI/IDE `inject`, and `rsrs mcp` calls with zero user-feature reduction

### Requirement: Automated Client2 PR Visual Preview
Any PR altering `apps/client2` frontend or desktop UI assets MUST run Playwright against Mock Runtime in a tokenless sandbox and embed `en`/`zh` screenshots or MP4 recordings into the PR description.

#### Scenario: UI styling PR opened on Client2
- **GIVEN** an Implementer opens a PR modifying `apps/client2` model card layout
- **WHEN** `ui-preview.yml` completes
- **THEN** the PR body SHALL contain updated bilingual screenshots and MP4 recordings for rapid visual sign-off

### Requirement: Fixed Desktop Geometry and Floating Toast Notices
All 16 Client2 desktop views SHALL keep page and window scroll height stable during option changes. Notices MUST float outside document flow.

#### Scenario: Show and dismiss a notice after changing options
- **GIVEN** any of the 16 desktop views at a fixed window size
- **WHEN** a user changes an option and a notice appears and disappears
- **THEN** the outer scroll height and card positions remain constant

### Requirement: Two-Level Models Screen and Aligned Setup Wizard
Models MUST show four family cards, a fixed two-row variant grid, a mirror selector with inline custom URL, and one engine and action dock. The probe MUST open a modal with metrics, copyable diagnostics, and a reporting link. The Setup Wizard MUST show `Granite 311M R2 (quint8_avx2)` as its preset.

#### Scenario: Open two families and test a candidate
- **GIVEN** the user is on Models
- **WHEN** the user changes from a two-variant family to an eight-variant family and tests installed weights
- **THEN** the variant region retains its height and the modal shows the probe result

### Requirement: Overview and Model Activity Cards
Overview MUST show the active model and index coverage in a fixed-height card. Models MUST show fixed-height cards for live inference and the switch pipeline, using structured fields and SSE progress. Snapshot JSON MUST be available through a copy action only.

#### Scenario: Follow a model switch
- **GIVEN** a model switch is running
- **WHEN** Models receives an operation event
- **THEN** progress and the activity log update within the existing card bounds, and the snapshot can be copied

### Requirement: Mock Runtime Probe and Delete Parity
The Mock Runtime MUST implement the OpenAPI probe and delete endpoints. `E2E-008` MUST assert probe success, preservation of the active model, rejection of active weight deletion, and successful non-active weight deletion.

#### Scenario: Run the mock acceptance flow
- **GIVEN** the `rich-1k` scenario
- **WHEN** `E2E-008` probes the default model and attempts both deletions
- **THEN** the probe succeeds, the active assets remain selected, active deletion returns HTTP 409, and non-active deletion returns HTTP 200

### Requirement: Automated Frontend Asset Budgets and 16-Page Prototype Parity
`apps/client2/scripts/test-prototype-and-budget.mjs` MUST execute inside `apps/client2/scripts/run-frontend-ci.mjs` to enforce static `.js`/`.css`/`.html`/per-file byte budgets, 16-page `prototypes/pages/`-to-Client2 view parity, shared fluid scaling tokens, and zero OpenAPI route gaps.

#### Scenario: Unbounded frontend bundle growth or missing page parity fails Client2 CI
- **GIVEN** the Client2 frontend asset tree, `prototypes/pages/`, `prototypes/tokens/tokens.css`, and `apps/runtime/scripts/v1-reviewed-route-gaps.json`
- **WHEN** `apps/client2/scripts/run-frontend-ci.mjs` runs `apps/client2/scripts/test-prototype-and-budget.mjs`
- **THEN** the check verifies every budget ceiling, all 16 canonical pages, fluid root typography scaling parity, and an empty route-gap list.
