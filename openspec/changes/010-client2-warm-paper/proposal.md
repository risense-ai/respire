# Change 010: Client2 Warm Paper & Amber Incremental Polish, Close Confirmation, Live Telemetry & Overlay Quickpanel

Surfaces: client2-ui, client2-host

## Why

While `apps/client2/` already runs on a zero-build ES module frontend, several surfaces lagged behind the Warm Paper & Amber visual direction and practical desktop ergonomics:
1. Navigation, segmented controls, checkboxes, dialogs, and Memory/Diary/Onboarding/Quickpanel views used inconsistent neutral or green selection highlights and mixed 4px/6px radii.
2. Clicking the window close button minimized directly to the tray without offering a choice or remembering user preference (`ask` / `tray` / `quit`).
3. Models live telemetry updated too slowly for real-time visual feedback during local inference.
4. The tray quickpanel rendered a vertical scrollbar and shifted height when inline notices appeared.

## Goals

- Apply Warm Paper & Amber tokens, unified control radii, elevated segmented controls, warm amber selection/focus states, and compact 4-row Overview recall stats with full-table modal directly on the existing zero-build `apps/client2/internal/desktop/frontend/`.
- Add `closeBehavior` preference (`ask`, `tray`, `quit`) with a close confirmation modal ("Remember my choice"), `/api/window-hide` and `/api/window-quit` endpoints, and `WindowClosing` hook.
- Add `GET /api/live-telemetry` and 1-second recursive polling for the Models live latency sparkline (60-sample window).
- Expand the tray quickpanel cleanly to a fixed content height (`overflow: hidden`) and float `#notice` as an overlay tip that never alters panel height.

## Non-Goals

- Introducing a frontend bundler or replacing the zero-build ES module architecture.
- Modifying remote Stitch prototypes or adding Go-side SQLite/state-machine logic.
- Removing any of the 16 canonical Client2 views or CPU/GPU/NPU engine options.
