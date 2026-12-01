# Desktop Client2 UI & Host Shell

## Requirements

### Requirement: [REQ-UI-001] Full 16-View Prototype Parity and Asset Budgets
Client2 MUST preserve all 16 canonical desktop views (`accounts`, `diary`, `grants`, `injection`, `models`, `organize`, `overview`, `quickpanel`, `recall`, `session-import`, `settings`, `space-members`, `stats`, `storage`, `wizard`, `workspace`) in exact parity with `prototypes/pages/`, shared fluid root tokens in `prototypes/tokens/tokens.css`, and static frontend byte budgets enforced by `apps/client2/scripts/test-prototype-and-budget.mjs`.

#### Scenario: Prototype and asset budget check detects missing view or budget breach
- **GIVEN** the Client2 frontend asset tree and `prototypes/pages/`
- **WHEN** `apps/client2/scripts/run-frontend-ci.mjs` runs `apps/client2/scripts/test-prototype-and-budget.mjs`
- **THEN** all 16 views, fluid scale tokens, and `.js`/`.css`/`.html`/single-file byte caps pass.

### Requirement: [REQ-UI-002] Fixed Desktop Geometry, Zero Nested Card Scrollbars & Zero Text Overflow
All 16 Client2 views MUST expand cards naturally inside outer page scroll without nested card or grid scrollbars, float notices out of document flow without layout shift, and prevent horizontal text clipping across 1180, 1024, and 800 pixel desktop widths.

#### Scenario: Desktop layout remains stable across widths and notices
- **GIVEN** Client2 rendered at 1180, 1024, and 800 pixel viewport widths
- **WHEN** `apps/client2/scripts/test-layout-stability-e2e.mjs` and `apps/client2/scripts/test-desktop-text-overflow-e2e.mjs` run
- **THEN** zero nested card scrollbars, zero text overflow violations, and zero notice-induced geometry shifts occur.

### Requirement: [REQ-UI-003] Models Screen Two-Level Selection, Probe Gate & Target Switch Status
Models MUST present the four curated families, wrapping variant cards, mirror selector with custom URL, and unified engine/action dock where Enable stays disabled until candidate probe succeeds. During shadow switches, the live inference card MUST retain the serving model while the task card and live shadow progress bar display target model, quantization variant, and engine, keeping switch errors separate from `retrieval_index.error`.

Models MUST consume optional `OperationStatus.phase`, `done`, and `total` directly from status and SSE payloads without message regex parsing. A `switch-diary` frame with `done` and no `total` MUST display the phase and processed fragment count without inventing a denominator or deriving a percentage from that count. A known total, including zero, MUST display exact `done`/`total` counts. When structured fields are absent, Models MUST retain the existing generic operation percentage display. Human-readable `message` wording MUST NOT determine progress semantics. Models MUST accept throttled intermediate updates, display every received phase change and exact final count, and clear structured phase/count display on completed, failed, or cancelled snapshots.

#### Scenario: Shadow switch displays target identity and separates routine rebuild state
- **GIVEN** an active shadow switch alongside an independent `retrieval_index.error`
- **WHEN** Models renders live progress events including `switch-diary`
- **THEN** live inference retains the serving model, the task card and shadow bar display target model, variant, and engine with structured phase and processed fragment count (or exact `done`/`total` when known), throttled unknown-total updates require no message regex parsing, and routine `background: true` indexing never disables Probe, Enable, or Delete.

#### Scenario: Structured diary counts survive wording changes and clear at termination
- **GIVEN** Models receives `switch-diary` progress with optional structured counts and arbitrary human-readable messages
- **WHEN** the operation reports an unknown total, a final known total, and then completed, failed, or cancelled state
- **THEN** Models SHALL render processed counts followed by exact counts, including `0`/`0`, independently of message wording, clear structured phase/count display at termination, and preserve generic percentage rendering for payloads without structured fields.

### Requirement: [REQ-UI-004] Thin Desktop Host Boundary (No SQLite or Business State Machines)
`apps/client2` MUST operate solely as a desktop shell, tray, OS proxy/keyring bridge, and OpenAPI/SSE client over `packages/runtime-sdk-go`. It MUST NOT import any SQLite driver in `apps/client2/go.mod`, duplicate Runtime account/space/model state machines in Go, or add `cli.exec` argument tables.

#### Scenario: Guardrail blocks direct SQLite import in Client2
- **GIVEN** `apps/client2/go.mod`
- **WHEN** `scripts/check-guardrails.mjs` runs
- **THEN** any `go-sqlite3` or `sqlite3` dependency fails the check immediately.

### Requirement: [REQ-UI-005] Bilingual Visual Preview and Offline Mock Parity
Client2 UI changes MUST keep `prototypes/pages/` and `prototypes/mock-api/` synchronized in `en` and `zh` so Playwright visual preview and `prototypes/mock-api/` tests verify every UI state deterministically.

#### Scenario: Mock API parity passes against OpenAPI contract
- **GIVEN** `prototypes/mock-api/` fixtures and server handlers
- **WHEN** `node --test prototypes/mock-api/*.test.mjs` runs
- **THEN** mock responses match `contracts/runtime-api/openapi.yaml` and prototype pages render both locales cleanly.

### Requirement: [REQ-UI-006] Incremental Warm Paper & Amber Polish on Zero-Build Client2
Client2 MUST apply the Warm Paper & Amber visual refinements directly on the zero-build ES module frontend (`apps/client2/internal/desktop/frontend/`) without introducing a frontend bundler: 3-group sidebar navigation with warm amber active bar and elevated workspace card, unified 10px card/12px dialog radii with theme-matched backdrop, warm amber checkboxes and tab underlines, compact 4-row Overview recall stats with full-table modal, segmented Theme/Layout/Language controls in Settings, configurable window close confirmation (`closeBehavior`: `ask`, `tray`, `quit`), 1-second live inference telemetry sparkline (`GET /api/live-telemetry`), warm amber Models/Memory/Diary/Onboarding selections, and a fixed-height tray quickpanel with floating overlay notice tips while preserving full CPU/GPU/NPU support and remote Stitch prototypes as design reference.

#### Scenario: In-place visual polish preserves asset budgets and layout stability
- **GIVEN** the updated zero-build assets under `apps/client2/internal/desktop/frontend/`
- **WHEN** `scripts/check-guardrails.mjs` and `apps/client2/scripts/test-prototype-and-budget.mjs` run
- **THEN** all byte budgets, zero-CJK guardrails, and desktop layout invariants pass.

#### Scenario: Close confirmation honors remembered user preference
- **GIVEN** `closeBehavior` set to `ask`, `tray`, or `quit` in host preferences
- **WHEN** the user closes the main desktop window
- **THEN** `ask` prompts whether to minimize to tray or quit (with optional persistence), while `tray` hides and `quit` terminates directly.

#### Scenario: Tray quickpanel expands without scrollbars and floats notice tips
- **GIVEN** the tray quickpanel popup window
- **WHEN** status or error notifications are triggered
- **THEN** `#notice` renders as an overlay tip without altering quickpanel height or introducing body scrollbars.
