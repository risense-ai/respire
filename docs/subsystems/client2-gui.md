# Client2 GUI

Client2 is the Wails desktop shell, tray, OS proxy/keyring bridge, and Runtime
client. The zero-build ES module frontend renders Runtime state; Runtime retains
account, space, model, and storage authority.

## Source of truth

- [Host SDK adapter](../../apps/client2/internal/host/runtime_sdk.go) and
  [desktop API](../../apps/client2/internal/desktop/api.go) connect UI actions to Runtime.
- [Frontend](../../apps/client2/internal/desktop/frontend/),
  [Models page](../../apps/client2/internal/desktop/frontend/pages/models.js), and
  [Runtime operations](../../apps/client2/internal/desktop/frontend/ui/core.js)
  own rendering and operation subscriptions.
- [Prototype gallery](../../prototypes/pages/),
  [shared tokens](../../prototypes/tokens/tokens.css), and
  [Mock Runtime](../../prototypes/mock-api/) provide deterministic design verification.
  [Prototype and budget tests](../../apps/client2/scripts/test-prototype-and-budget.mjs)
  check view coverage; [Client2 guards](../../apps/client2/guards_test.go)
  enforce the host's code boundaries. Run `make check` for repository checks.

The migration baselines are
`git show 4848d1b:openspec/specs/desktop-ui/spec.md` and
`git show 4848d1b:openspec/specs/prototypes-and-e2e/spec.md`.

## Runtime paths

User actions pass through the desktop bridge and the generated Go SDK to Runtime.
The host reads health capabilities, binds requests to the current serving identity,
and reports typed failures. Frontend pages render the resulting state and dispose
subscriptions when their page or profile changes.

Long operations use Runtime operation IDs and SSE. A snapshot-only Runtime uses
its supported snapshot path, while SSE transport failure is surfaced rather than
silently starting polling (`Runtime SSE delivers progress and completion without state or snapshot polling`,
`SSE transport failure is explicit and never starts a hidden poller`). See the
[operation tests](../../apps/client2/scripts/test-runtime-operations.cjs).

Organize, session import, access grants, memory dump tools, and the onboarding import step are retired from the desktop UI. Runtime and CLI capabilities remain available through their existing contracts.

## Local recall

Models retains model management, local index repair through Recompute vectors (index_rebuild), and Recall verification. Verification runs local recall; the benchmark checkbox runs nine local rounds. Retrieval mode, Five-Axis Fusion, and High-Quality Recall Service settings are removed.

## Failure/compatibility rules

### Anonymous usage telemetry

Client2 enables `telemetryEnabled` on fresh installs and when migrating a
preference file that lacks the field; an explicit `false` remains disabled.
Settings exposes the switch and a JSON preview. Saving an opt-out
cancels an active shipment, clears the anonymous UUID and counters, and removes
`telemetry-buckets.json` from the Client2 root. Re-enabling creates a new UUID.

The desktop bridge accepts only bounded view counters and allowlisted actions.
Configuration snapshots contain fixed choices, booleans, model slugs, and agent
counts, never account identifiers, model paths, mirror URLs, or issue content.
Cumulative daily previews and unsent deltas are retained separately for 14 UTC
days. A successful batch POST acknowledges only the captured deltas, preserving
events recorded during the request. A failed POST retains pending data.

Shipping starts after one minute, repeats every six hours, and gets a final
1.5-second shutdown attempt through the host HTTP client. Named isolated
instances suppress remote shipping unless `RESPIRE_TELEMETRY_URL` is explicitly
set. The default endpoint is `https://telemetry.rsrs.rs/v1/client2/batch`.
See [Go telemetry tests](../../apps/client2/internal/desktop/telemetry_test.go)
and the bilingual [telemetry E2E](../../apps/client2/scripts/test-telemetry-e2e.mjs).

<a id="req-ui-001"></a>
### Requirement: [REQ-UI-001] Keep all 13 views and asset budgets

Preserve `accounts`, `diary`, `injection`, `models`,
`overview`, `quickpanel`, `recall`, `settings`, `space-members`,
`stats`, `storage`, `wizard`, and `workspace`. Update each view's prototype and
production module together. Keep the shared fluid root scale and existing
JavaScript, CSS, HTML, and single-file byte budgets.

The [prototype and budget check](../../apps/client2/scripts/test-prototype-and-budget.mjs)
is part of [frontend CI](../../apps/client2/scripts/run-frontend-ci.mjs)
(`Client2 frontend assets stay within deterministic size budgets`,
`all 13 prototype pages match Client2 views, fluid tokens, and zero OpenAPI route gaps`).
View presence and asset size do not prove every workflow works; account/space
operations, sync, portable JSON import, and model controls retain their own
functional acceptance requirements.

Accounts & Spaces presents one Account & Sync card for identity, browser and
password login, registration, offline initialization, recovery-key export, cloud
logout, autosync, and portable JSON memory export/import. JSON transfers use
`memory_export` / `memory_import` in the active account and space; export before
switching, then import into the destination. Independent diary source files are
not part of this JSON format. Files contain plaintext and must be
kept private. Both native file dialogs accept only `*.json`. Advanced contains
Custom Server URL, Change Master Password, sync conflicts, and Forget Local
Identity. Normal login continuation and issued-material save acknowledgement
remain mandatory.

Saved Accounts retains listing and switching. Removing a non-current, non-main
account uses the existing Runtime-coordinated local profile removal path,
including identity checks and result recovery. Spaces retains create, join,
switch, remove, invitations, and member/role management. Legacy migration, the
manual decryption-material form, share import, database backup, and preferences
backup are retired from the desktop UI. Runtime/CLI compatibility remains.
See [account state tests](../../apps/client2/scripts/test-account-session-state.cjs),
[JSON dialog tests](../../apps/client2/internal/desktop/files_test.go), and
[bilingual account E2E](../../apps/client2/scripts/test-accounts-migration-e2e.mjs).

<a id="req-ui-002"></a>
### Requirement: [REQ-UI-002] Stable desktop geometry

Cards grow inside the outer page scroll. Do not introduce nested card or grid
scrollbars. Preserve the sidebar resizer and intentional modal scrolling.
Notices float outside layout flow so showing or dismissing them does not move
cards or change outer scroll height. Prevent horizontal clipping at desktop
widths 1180, 1024, and 800 pixels.

Run both [layout stability](../../apps/client2/scripts/test-layout-stability-e2e.mjs)
and [text overflow](../../apps/client2/scripts/test-desktop-text-overflow-e2e.mjs)
checks. A static screenshot at one width cannot establish these invariants.

<a id="req-ui-003"></a>
### Requirement: [REQ-UI-003] Models selection and operation identity

Render two family cards: Granite 311M R2 (quint8_avx2, recommended default)
and BGE-M3 (quantized). There is no variant picker on Models or onboarding.
Keep mirror selection with an inline custom URL and a unified CPU/GPU/NPU
engine/action dock. Any active family/variant outside those two pins appears
in a read-only legacy banner and continues serving until explicitly switched.
The workflow remains Download, Probe, then Enable through shadow indexing. Enable remains unavailable
until the selected non-active candidate passes its probe. Preserve active/shared
asset protection independently of the selected engine
(`active weights stay protected when choosing another engine, and probe can re-test`).

During switching, the live inference card retains the serving model. The task
card and shadow progress show the target model, quantization variant, and engine.
Resolve those three fields from one matching operation record; never fill gaps
using a previous operation. Submission, progress, error, and settlement require
matching nonempty operation IDs. A retry suppresses stale failure text until its
own result arrives (`a running switch ignores target metadata and errors from a previous switch`,
`switch settlement requires the submitted operation identity`).

Read `phase`, `done`, and `total` directly from Runtime. `switch-diary` displays
processed fragments with no fabricated denominator when total is absent; known
totals include exact `0/0`. Terminal snapshots clear those structured fields.
When fields are absent, retain the legacy generic percentage display. Do not
parse `message` to infer progress. Bare download `verify` is not a switch phase
(`SSE diary counts stay indeterminate until the final count and reset the stall timer`,
`old Runtime message-only progress stays a percentage-only switch in new Client2`).

Keep foreground activity and shadow-building badges distinct. Display
`retrieval_index.error` once under Local Index, separately from the active task
error. Routine `background: true` indexing never disables Probe, Enable, or Delete
(`background indexing keeps Probe, Enable and Delete available in index and verify phases`).
Overview's Shadow Indexing state takes precedence over index-failure status
without hiding the error line. Snapshot JSON is available through copy only.
See [Models tests](../../apps/client2/scripts/test-models-page.cjs) and
[the model lifecycle](core-and-models.md).

<a id="req-ui-004"></a>
### Requirement: [REQ-UI-004] Keep the desktop host thin

Use [the generated Go SDK](../../packages/runtime-sdk-go/) and supported Runtime
transport. Do not add SQLite drivers, Go account/space/model state machines, or
`cli.exec` argument tables. Preserve Runtime errors and distinguish terminal
results from transport failures (`TestRuntimeSDKCapabilityNegotiation`,
`TestRuntimeSDKRecoveryDistinguishesTerminalAndTransportFailures`).
See [host SDK tests](../../apps/client2/internal/host/runtime_sdk_test.go).

OS integration remains host work: windows, tray, proxy, keyring, and process
launch. Runtime is still the authority after logout, profile switching, or restart.
Never turn a missing or malformed identity into a default active account.

Agent Integrations and onboarding only list locally detected tools. The read-only
catalog covers 12 official plugin hosts and seven MCP clients. Binary/config
detection establishes host presence; host plugin paths or parsed MCP transport
entries establish installation. A cached Client2 download does not count. Paths,
host home overrides and PATH lookup are injectable for isolated tests. Malformed
or unreadable configuration reports an error and never authorizes a write.

Installed tools show an Installed badge. Other detected tools offer Copy Install
Prompt, with concise English instructions for that host's official plugin or MCP
configuration. Copy Generic MCP Prompt is also available for `rsrs mcp`. These
controls only copy text; Client2 never installs packages, executes host commands,
edits prompt/config files, cleans legacy blocks, or records an activity preference.
Detection refreshes when the window regains focus and stops when its view closes.
See [integration tests](../../apps/client2/internal/desktop/integrations_test.go)
and [bilingual browser tests](../../apps/client2/scripts/test-integrations-stream-e2e.mjs).
The desktop UI stream still requires response controller write deadlines and
flushing; buffered WebView2 responses return 501 before subscribing. See
[UI stream tests](../../apps/client2/internal/desktop/ui_stream_test.go).

<a id="req-ui-005"></a>
### Requirement: [REQ-UI-005] Bilingual preview and Mock Runtime parity

Keep prototype pages and mock responses synchronized with the actual frontend
and OpenAPI contract. Verify `en` and `zh` using dedicated translation files or
fixtures; source and reference prose remain English. Use
[parity tests](../../prototypes/mock-api/parity.test.mjs) and
[gallery tests](../../prototypes/mock-api/gallery.test.mjs) for deterministic states
(`canonical parity is exactly 90 methods with no missing or extra templates`,
`typed SSE covers completed, rollback failure, cancellation, and terminal replay`).

UI PRs include bilingual screenshots or recordings from the tokenless sandbox.
Mock gallery coverage, compiled WebUI with Mock Runtime, and native Wails with
compiled Runtime are separate evidence. See the
[compiled WebUI guide](../../test-cases/client2-e2e/compiled-webui/README.md) and
[layout runner](../../test-cases/client2-e2e/run.mjs); neither static layout nor
mock data proves native account or model behavior.

<a id="req-ui-006"></a>
### Requirement: [REQ-UI-006] Warm Paper and Amber behavior

Keep the zero-build frontend: two sidebar groups, amber active indicators,
elevated workspace card, 10px card/12px dialog radii, theme-matched backdrop,
amber checkboxes/tab underlines, and segmented Theme/Layout/Language settings.
Overview uses compact four-row recall stats with a full-table modal. Preserve
CPU, GPU, and NPU selection rather than treating styling as a feature reduction.

Closing the main window always hides it to the tray. The first WindowClosing
check remains `shouldInterceptClose()` so shutdown, update restarts and OS logoff
can close windows without being intercepted (L-016). Exit remains in the tray menu.
Settings uses canonical CSS fluid typography; historical `respire-appearance`
storage is ignored, and Ctrl+Wheel has no application zoom handler. Runtime
always connects or starts on launch. The diary uses the concise default; the
desktop no longer exposes a diary mode selector. App language changes sync the
CLI language in the host background. Runtime Data Directory is read-only with
an Open Folder action; migration and switching forms are retired. The Settings
sub-tabs are Settings, Updates and Diagnostics; operation subscriptions remain
available to their owning workflows.

Updates has one Auto-Update switch for Client2, Runtime and CLI, a unified
Release/Dev Update Channel, current/latest versions and one Check/Update action
(Restart & apply when staged). Release selects `stable`; Dev selects `dev`.
Selecting either channel saves both `clientChannel` and `runtimeChannel` together.
Manual `POST /api/updates/check`, tray checks and background polling share a
per-channel cache with `minUpdateCheckInterval = time.Hour`, including failed
checks; repeated checks within one hour on the same channel return its cached
snapshot without upstream requests. Switching channels selects that channel's
snapshot rather than reusing the other channel's result.
Catalog and component metadata responses are also cached for an hour; catalogs
are revalidated with ETags when available. Retired preference fields remain
readable and normalize to the single policy. Checks and installation have one
owner; failed Client2 downloads stay retryable and deferred Runtime activation
stays pending until the serving image is verified. Native restart and
active-operation safety checks remain in force.
See [clock boundary tests](../../apps/client2/internal/desktop/update_checks_test.go),
[host policy tests](../../apps/client2/internal/host/update_policy_test.go),
[installation lifecycle tests](../../apps/client2/internal/desktop/update_apply_test.go) and
[bilingual settings E2E](../../apps/client2/scripts/test-settings-minimal-e2e.mjs).

Settings also exposes a LAN Sharing panel (off by default, `client.json`
`allow_lan`) backed by `GET /api/state` (`lan` snapshot) and `POST /api/lan-set`,
`POST /api/lan-token-reset`, and `POST /api/lan-token-revoke`: generated LAN
tokens are displayed once with Copy/Dismiss actions and never persisted in web
storage. Developer & Agent Integrations places an MCP Server panel above Agent
Plugins & MCP. It shows the local no-auth HTTP MCP URL and the LAN Bearer-auth
URL from `GET /api/integrations-state`, plus LAN status and token source. The
panel provides the same LAN toggle and confirmed token reset/revoke actions as
Settings. Copy Local MCP Config produces HTTP MCP JSON without authorization;
Copy LAN MCP Config includes a Bearer header with the one-time visible token or
`<YOUR_LAN_TOKEN>` when none is visible. The token box offers Copy token, Copy
LAN MCP Config and Dismiss; dismissal, revocation and leaving the page clear the
visible token without writing it to localStorage or sessionStorage. See the
[bilingual MCP E2E](../../apps/client2/scripts/test-integrations-stream-e2e.mjs).
Live inference telemetry uses `GET /api/live-telemetry` at one-second
intervals. At 360px width, Quickpanel fits its height to a two-column, three-row
grid: Local Memories, Cloud Memories, Pending Sync, Index Status, Last Inference
Time, and Last Sync Time. It has no Sync or Inference & Index detail tables.
Times wrap without clipping; missing times display localized Never. Inference
uses the process-local `inference.last_inference_unix` health snapshot; sync uses
`last_success_at` / `last_sync_at`, with the scheduler's `last_success_unix`
retained for legacy Runtime replies. Notices overlay the panel without shifting
its height. `test-quickpanel-e2e.mjs` covers both languages, scaling, times,
buttons, and zero scrollbars. Updates retain compact single-row actions and change Download
to Restart & apply when staged. The setup preset remains Granite 311M R2
(`quint8_avx2`). Host preference and bridge behavior has direct checks
(`TestPatchPreferencesKeepsUnsentFields`,
`TestDesktopBridgeRoutesLiveTelemetryWindowAndPanelSize`).

## Local verification

Run from the repository root. Browser checks require the Playwright and Chromium
paths accepted by the frontend runner. Go checks require the generated SDK and
the platform's desktop build dependencies.

```powershell
node --test apps/client2/scripts/test-prototype-and-budget.mjs
node --test apps/client2/scripts/test-runtime-operations.cjs apps/client2/scripts/test-models-page.cjs
node --test prototypes/mock-api/*.test.mjs
node apps/client2/scripts/test-layout-stability-e2e.mjs
node apps/client2/scripts/test-desktop-text-overflow-e2e.mjs
node apps/client2/scripts/run-frontend-ci.mjs
go -C apps/client2 test ./internal/host -run TestRuntimeSDK
go -C apps/client2 test ./internal/desktop -run 'TestPatchPreferences|TestDesktopBridgeRoutes'
```
