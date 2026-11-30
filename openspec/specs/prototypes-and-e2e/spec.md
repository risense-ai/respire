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
All 16 Client2 desktop views SHALL expand panels to full content height without nested card or grid scrollbars, while preserving outer page scroll, `#sidebar-resizer`, modal scroll areas, and out-of-flow floating notices.

#### Scenario: Show and dismiss a notice after changing options
- **GIVEN** any of the 16 desktop views at a fixed window size
- **WHEN** a user changes an option and a notice appears and disappears
- **THEN** panels exhibit zero nested card scrollbars and the outer scroll height and card positions remain constant

### Requirement: Two-Level Models Screen, Probe Gate, and Single-Row Updates Bar
Models MUST show four family cards, a wrapping variant grid without nested vertical scrollbars, a mirror selector with inline custom URL, and one engine and action dock. Non-active ONNX candidates MUST pass a load and inference probe before Enable unlocks in the UI and before Runtime admits a switch (`HTTP 409 probe_required`). The Updates cards MUST render compact single-row action controls whose primary Download button becomes Restart & apply when staged. The Setup Wizard MUST show `Granite 311M R2 (quint8_avx2)` as its preset.

#### Scenario: Open two families and probe a candidate
- **GIVEN** the user is on Models
- **WHEN** the user selects a non-active candidate and tests installed weights
- **THEN** Enable remains disabled until the probe passes, no nested vertical scrollbars appear, and the modal shows the probe result

### Requirement: Overview and Model Activity Cards
Overview MUST show the active model and accurate index status in an equal-height card. `Ready` requires no pending partial coverage, and `Shadow Indexing` applies only during active switch indexing and takes precedence over index failure in both the KPI badge and the progress strip. The KPI error line still shows `retrieval_index.error`. Overview and Models MUST classify routine indexing with `background: true` as a background rebuild, including during verification.

Models MUST show equal-height live inference and task cards, using structured fields and SSE progress. During a shadow switch, the live inference card MUST retain the serving model identity, and both the task card and the live shadow progress bar MUST show the target model, quantization variant, and engine, matching the target display in `prototypes/pages/screens.js`. The switch pipeline MUST map `switch-diary` to `Shadow Index` and show the live fragment count. The Live Inference card MUST keep `Foreground Active (N)` or `Online Idle` as its primary activity badge and show `Building Shadow Index` as a separate badge while shadow indexing is active. The Models task error slot MUST show only the active task error. Models MUST display `retrieval_index.error` once in a labelled line under Local Index in the Live Inference footer, during and after switching. Background indexing alone MUST never disable Probe, Enable, or Delete. Snapshot JSON MUST be available through a copy action only.

Client2 MUST use matching non-empty operation IDs for switch errors, progress records, and settlement. Before an Enable retry receives its operation ID, the task card MUST suppress previous errors. After acceptance, only the submitted operation can settle the retry. A receipt without a valid operation ID MUST be reported as an error. A remounted page following a Runtime switch MUST follow a newer pending switch when the current Runtime record advances. Client2 MUST classify switch phases using an explicit allowlist. Bare download `verify` is outside that allowlist.

Resolve a switch target as one model, variant, and engine record. Use the matching observed submission first, then the matching pending switch record, then the pending selection bound to the matching pending task. A legacy pending selection without a pending task can be used only during an allowlisted switch phase with no switch ID. Only an allowlisted switch phase can use a known catalog model from the operation item as a last resort. Keep absent fields absent.

#### Scenario: Follow a model switch
- **GIVEN** a shadow switch is running and `retrieval_index.error` is set independently of the switch
- **WHEN** Models receives a `switch-diary` progress event
- **THEN** the live inference card retains the serving model identity, the task card and live shadow bar show the target model, quantization variant, and engine, `Shadow Index` shows the updated fragment count, and the index error appears only under Local Index. The live card keeps its primary activity badge and adds a shadow indexing badge. Overview keeps Shadow Indexing and the progress strip while showing the index error on the KPI. The activity log updates and the snapshot can be copied.

#### Scenario: Retry after a failed switch
- **GIVEN** a previous switch failed and its terminal record is still present
- **WHEN** the user clicks Enable again and the new operation is accepted
- **THEN** Models never displays the previous error during the retry, only the new operation can settle it, and a partial target from the new operation cannot inherit fields from the previous one

#### Scenario: Verify a download asset
- **GIVEN** an active model asset download reports a bare `verify` phase
- **WHEN** Models renders that operation
- **THEN** it shows download progress and omits the switch target and switch pipeline

#### Scenario: Routine verification stays a background rebuild
- **GIVEN** only routine indexing with `background: true` is active
- **WHEN** indexing enters verification
- **THEN** Overview and Models keep it classified as a background rebuild, and Probe, Enable, and Delete remain subject only to their usual eligibility rules

### Requirement: Mock Runtime Probe and Delete Parity
The Mock Runtime MUST implement the OpenAPI probe, switch (`probe_required` gate), and delete endpoints. `E2E-008` MUST assert `409 probe_required` before probing, probe success, preservation of the active model, switch after probe, rejection of active/in-flight weight deletion, and successful non-active weight deletion.

#### Scenario: Run the mock acceptance flow
- **GIVEN** the `rich-1k` scenario
- **WHEN** `E2E-008` tests switching before/after probing the candidate and attempts deletions
- **THEN** unprobed switching returns HTTP 409 (`probe_required`), probing succeeds, switching succeeds with `202`, active/in-flight deletion returns HTTP 409, and non-active deletion returns HTTP 200

### Requirement: Automated Frontend Asset Budgets and 16-Page Prototype Parity
`apps/client2/scripts/test-prototype-and-budget.mjs` MUST execute inside `apps/client2/scripts/run-frontend-ci.mjs` to enforce static `.js`/`.css`/`.html`/per-file byte budgets, 16-page `prototypes/pages/`-to-Client2 view parity, shared fluid scaling tokens, and zero OpenAPI route gaps.

#### Scenario: Unbounded frontend bundle growth or missing page parity fails Client2 CI
- **GIVEN** the Client2 frontend asset tree, `prototypes/pages/`, `prototypes/tokens/tokens.css`, and `apps/runtime/scripts/v1-reviewed-route-gaps.json`
- **WHEN** `apps/client2/scripts/run-frontend-ci.mjs` runs `apps/client2/scripts/test-prototype-and-budget.mjs`
- **THEN** the check verifies every budget ceiling, all 16 canonical pages, fluid root typography scaling parity, and an empty route-gap list.
