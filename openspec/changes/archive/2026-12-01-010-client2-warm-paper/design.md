# Design: Change 010 — Client2 Warm Paper & Amber Incremental Polish

## Phase 1: Global Tokens, Navigation, Settings & Close Confirmation

- Add `--sidebar`, `--amber-soft`, `--amber-line`, and `--font-mono` tokens to `prototypes/tokens/tokens.css` and `apps/client2/internal/desktop/frontend/dashboard.part1.css`.
- Group sidebar navigation in `workspace.html` into three sections (`Workspace`, `Organize & Import`, `Engine & Connections`), hide `.nav-group` and active left bar in `body[data-layout="compact"]`, and style active nav items with `--amber-soft` and a `3px` `--amber` bar.
- Upgrade Overview recall stats (`pages/stats.js`) to a compact 4-row preview with a modal showing the full table.
- Upgrade Settings Theme, Layout, and Language selectors (`pages/settings.js`) to elevated segmented controls matching light (`--panel`) and dark (`#3a3326` / `#5b4f3b`) themes.
- Add `CloseBehavior` (`ask` default, `tray`, `quit`) to `internal/host/manager.go` preferences, wire `POST /api/window-hide` and `POST /api/window-quit` in `internal/desktop/business.go`, intercept `WindowClosing` in `internal/desktop/app.go` with `quitting atomic.Bool`, and render `openCloseDialog()` in `client.js` with a "Remember my choice" checkbox.

## Phase 2: Models & 1-Second Live Telemetry

- Fix `.model-variant-grid` 2-row height (`min-block-size: 13.625rem`, responsive reset below `1000px`), style `.model-choice` radio dots and `.model-engine-picker` elevated pills in `dashboard.part4.css`.
- Add `GET /api/live-telemetry` in `internal/desktop/business.go` returning `d.m.DashboardHealth(ctx)`.
- Expand `rpcLatency` in `pages/models-status.js` to a 60-sample sliding window with filled `.model-latency-area` and `1s` badge, and poll via recursive `setTimeout(..., 1000)` in `pages/models.js` (leaving existing 3000ms `setInterval` tests untouched).

## Phase 3: Memory, Diary & Onboarding

- Upgrade `.view-tabs` in `memory/workspace.part1.css` to an elevated segmented control (fixing dark selector `html[data-theme="dark"] .view-tabs button.active`) and align Memory tree/list/card/graph + Diary calendar/timeline (`workspace.part2.css`) + Onboarding wizard (`onboarding.css`) selections to `--amber` and `10px`/`8px` radii.

## Phase 4: Tray Quickpanel & Global Control Polish

- Raise initial `quickpanel` height to `640` in `app.go`, set `.qp-body` to `overflow: hidden` in `quickpanel.css`, clamp `.facts dd` to single-line ellipsis with `title` tooltips in `quickpanel.js`, and position `#notice` as a `fixed` overlay tip with auto-dismiss for status messages and zero `fit()` height recalculation.
