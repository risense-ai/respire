# Delta Specification: Client2 Warm Paper & Amber Incremental Polish (Change 010)

## ADDED Requirements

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
