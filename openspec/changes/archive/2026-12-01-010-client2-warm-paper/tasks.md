# Tasks: Change 010 — Client2 Warm Paper & Amber Incremental Polish

## Phase 1: Resource Registration (Commit First)

- [x] Author Change `010-client2-warm-paper` OpenSpec package (`proposal.md`, `design.md`, `tasks.md`, `specs/desktop-ui/spec.md`).
- [x] Add `REQ-UI-006` to `openspec/specs/desktop-ui/spec.md` and register it in `openspec/feature-inventory.json`.
- [x] Update `prototypes/tokens/tokens.css` with Warm Paper & Amber tokens (`--sidebar`, `--amber-soft`, `--amber-line`, `--font-mono`).

## Phase 2: Incremental Client2 Implementation & GUI Verification

- [x] Step 1: Global Warm Paper & Amber tokens, 3-group sidebar, Settings segmented controls, Overview 4-row stats modal, and `closeBehavior` confirmation dialog (`host/manager.go`, `desktop/{api,app,business}.go`, `client.js`, `ui/i18n.js`).
- [x] Step 2: Models & Index polish, `GET /api/live-telemetry`, and 1-second latency sparkline polling (`dashboard.part4.css`, `pages/models.js`, `pages/models-status.js`).
- [x] Step 3: Memory 4-view segmented switcher, tree/card/graph highlights, Diary calendar/timeline, and Onboarding wizard warm amber highlights.
- [x] Step 4 & 4b: Dark-mode `view-tabs` fix, compact layout `.nav-group` hide, global input/dropdown/focus/notice polish, and fixed-height tray quickpanel with floating overlay tips.
- [x] Verify all OpenSpec, guardrail, line-ratchet, spec-gate, JS unit/budget, and Go desktop/preferences checks pass cleanly.
