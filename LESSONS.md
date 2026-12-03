# LESSONS.md — Incident Ledger & Automated Guardrail Graduation

> **Repeated failures MUST graduate into deterministic CI checks and regression tests.**

## Graduation Rule (3-Strike Policy)

1. Whenever a production defect, CI regression, or multi-round PR rejection occurs, record an entry below (Symptom, Root Cause, Guardrail Target, Status).
2. **Once the same failure pattern appears ≥ 3 times** (or violates a hard architectural boundary), it MUST be converted into an automated CI check or permanent regression test (`guardrail` label).

---

## Historical Baseline Lessons

### L-001: Legacy Server Crates & Duplicate Contracts Lingering Inside CLI
- **Symptom**: After splitting repositories, `respire-cli` kept ~54,500 lines of legacy server code (`runtime/`, `crates/{core-sdk,app,app-domain,storage,crypto}`, and 14 `server`-gated files) plus 674 duplicated contract fixtures alongside `respire-runtime`.
- **Root Cause**: Splitting repos without dependency bans or build-manifest isolation allowed convenient cross-layer coupling to persist.
- **Guardrail Target (`003` / `004`)**: Enforce isolated `Cargo.toml` manifests per app in `risense-ai/respire` and run `scripts/check-guardrails.mjs` to block server/storage/cross-app dependencies in `apps/cli`.
- **Status**: CLI dependency guardrails are active. Change `004` is archived, and Change `003` remains active.

### L-002: Client2 Re-implementing 11k Lines of State Machines & Importing WASM SQLite
- **Symptom**: `respire-client2` imported `github.com/ncruces/go-sqlite3` (WASM) to inspect Runtime databases directly and wrote 52 Go files (~11,267 lines) duplicating account, space, model, and migration state machines.
- **Root Cause**: Runtime lacked typed HTTP/OpenAPI transaction APIs, tempting the desktop host to bypass Runtime.
- **Guardrail Target (`002` / `004`)**: Expose `/v1/host/transactions/*`, `/v1/spaces/*`, and `/v1/models/*` in `openapi.yaml`; fail CI whenever `apps/client2/go.mod` contains any SQLite dependency.
- **Status**: The `go.mod` ban is active in `check-guardrails.mjs`. `CARD-016` is closed.

### L-003: 4x–7x Back-to-Back Full-File SHA-256 Hashing on Model Load & Download
- **Symptom**: Multi-gigabyte embedding models were hashed up to 7 times across download, staging, publish, cold load, and startup checks, causing memory spikes, lock contention, and stalls.
- **Root Cause**: No single-pass streaming verification contract existed across layers, and no regression test asserted hash pass count or memory bounds.
- **Guardrail Target (`004` / `005`)**: Enforce single-pass streaming SHA-256 on Runtime load/download, drop redundant `.onnx` requirement in CPU-owned `.ort` mode, and assert budgets in E2E tests.
- **Status**: `CARD-014` and `CARD-018` are closed. The [canonical guardrails](openspec/specs/architecture-guardrails/spec.md) retain the single-pass verification requirement.

### L-004: Plugins & Clients Shelling Out via CLI Arguments Failing on Windows
- **Symptom**: Passing prompts, memories, and batch payloads through `cli.exec` / subprocess argv triggered Windows `CreateProcess` command-line length limits, quote escaping corruption, and encoding issues.
- **Root Cause**: Missing standard local HTTP REST + SSE contract forced external tools to tunnel RPCs through CLI arguments.
- **Guardrail Target (`002` / `005`)**: Route all clients and plugins over OpenAPI 3.1 HTTP or `rsrs mcp` stdio, backed by mandatory Windows 100 KB+ UTF-8 JSON E2E tests.
- **Status**: The [canonical Runtime API spec](openspec/specs/runtime-api/spec.md) retains the transport requirement. `CARD-018` records Windows HTTP and MCP evidence.

### L-005: Unbounded CI Workflow & One-Off Script Sprawl
- **Symptom**: `respire-cli` accumulated 23 workflows (5,745 lines of YAML) and 125 scripts (~39k lines) from ad-hoc release recovery patches, slowing PR feedback and hiding real failures.
- **Root Cause**: No workflow budget cap and no path-filtered Monorepo gate.
- **Guardrail Target (`003` / `004`)**: Cap `.github/workflows/*.yml` at 5 core pipelines in `check-guardrails.mjs` and route per-app CI via `detect-changes` + `ci-gate`.
- **Status**: Active in `risense-ai/respire`.

### L-006: Non-English Text Drifting into Docs, Scripts, and Comments
- **Symptom**: Mixed-language prose made repository instructions harder to follow and reviews less consistent.
- **Root Cause**: No automated scanner prevented non-English prose from being committed outside UI i18n resources.
- **Guardrail Target (`001` / `004`)**: Enforce Zero-CJK across the monorepo through the OpenSpec validator for governance files and monorepo guardrails for product code. Exempt only UI i18n paths.
- **Status**: Active in `validate-openspec.mjs` and `check-guardrails.mjs`.

### L-007: Audit Closeout Is Not Publication

- **Observation**: The private Core template and pre-publication audit merged after a `CONDITIONAL` Verifier verdict. The remaining template-path limitation applied only to the private archive.
- **Practice**: Keep audit and publication evidence separate. Preserve third-party notices, keep legacy Core private, and use the published noncommercial license only for the new public repositories.
- **Status**: [CARD-002](https://github.com/risense-ai/respire-resources/issues/2) is closed. This records one governance lesson, not a new automated gate.

### L-008: In-Flow Status Banners and Hidden Quantization Selection Causing Jitter and Switch Failures

- **Symptom**: Status banners shift controls, and hidden variant selection can enable the wrong weights or fail a switch.
- **Practice**: Float notices, reserve space for variant options, and pass the selected variant through download, probe, and enable.
- **Status**: OpenSpec `007` proposes the layout and model lifecycle changes.

### L-009: Desktop Text Overflow at Narrow & Standard Window Widths
<!-- respire-lessons-audit: category=desktop-text-overflow -->

- **Symptom**: Long Overview notes, memory titles, diary counts, and model card text crossed their container edges at desktop widths.
- **Root Cause**: Some text could not wrap, and some flex and grid items could not shrink to fit their columns.
- **Guardrail Target**: Run `test-desktop-text-overflow-e2e.mjs` through `run-frontend-ci.mjs` to check local text bounds and page widths at 1180, 1024, and 800 pixels in Chromium, including onboarding cards.
- **Status**: The Client2 frontend CI runner includes the regression test.

### L-010: Session Completion Verification Across Process & Restart Boundaries
<!-- respire-lessons-audit: category=session-completion -->

- **Symptom**: Private account completion, login merge confirmation, and CLI logout restart checks could accept stale or swapped serving Runtime identities if completion checkpoints were not re-verified across callback and restart boundaries.
- **Root Cause**: Partial or single-point checks allowed identity, target profile, generation, or pending operation state to drift between admission, merge offer, live health verification, and maintenance handoff without permanent regression coverage in CI.
- **Guardrail Target**: Enforce Runtime `target_identity`, `merge_offer`, and `registration` failure-mode tests alongside CLI `autostart::supervise::launch_authorization::identity_write_control::tests::` executed unconditionally in `.github/workflows/ci.yml` (`cli-ci`) and asserted by `apps/cli/scripts/test-account-rejection-source.py`.
- **Status**: Active across Runtime test suites, CLI regression suites, and `cli-ci`.

### L-011: Nested Card Scrollbars, Unprobed Switch Admission, and Narrow Shadow-Serving Allowlists
<!-- respire-lessons-audit: category=desktop-nested-scrollbars-and-shadow-switch -->

- **Symptom**: Desktop cards clipped content behind internal scrollbars (`Updates`, `Models`, `Overview`), unprobed model/engine switches entered stalled candidate builds, `Overview` mislabeled `scheduled` indexing as `Shadow Indexing`, and shadow switches blocked `query-log` / `diary` / `forget` with `model_switch_busy`.
- **Root Cause**: Fixed `block-size` + `overflow: auto` was applied to inner panels instead of expanding cards naturally inside `.view-scroll`; switch admission lacked a probe verification gate; and shadow-serving admission used a narrow allowlist rather than blocking only lifecycle-conflicting commands.
- **Guardrail Target**: Assert zero nested card scrollbars and probe-before-enable enforcement in `test-layout-stability-e2e.mjs`, `test-models-e2e.mjs`, `test-models-page.cjs`, `test-client-refresh.cjs`, and Runtime `model_switch` / `shadow_switch` suites.
- **Status**: Active across Runtime and Client2 regression suites (`#144`, `#145`, `#146`).

### L-012: Idle Status Polling Self-Exciting Full-Disk Diary SHA-256 Scans & Unbounded CPU Background Threads
<!-- respire-lessons-audit: category=runtime-idle-cpu-and-diary-index-loop -->

- **Symptom**: While inference was idle, `rsrs-runtime` spun one worker core at ~100% and read ~152 MB per 3 seconds (1.69 TB in 4.5 hours), while background CPU indexing spiked a 20-core laptop to ~67.5% total CPU and repeatedly failed with `diary source changed while indexing; retry`.
- **Root Cause**: Non-exclusive RPC dispatch called `kick_index()` on read-only `status` polls (keeping `client2` on its 3s active poll cadence); the background loop ran full-disk SHA-256 `diary::needs_rebuild()` on every wake-up and unconditionally invoked `diary::rebuild_with_progress()` even when no diary changed; `rebuild_with_progress` re-decrypted and write-committed every unchanged historical diary; and default `background_threads` used `(cores - 1).clamp(1, 16)`.
- **Guardrail Target**: Enforce quiet-idle read dispatch (`index_kick_tests`), SQL/metadata-only `diary::index_missing` and incremental `diary::rebuild_incremental_with_progress` (`diary::incremental_tests`), and bounded default `(cores / 2).clamp(1, 6)` background threads (`inference_policy::tests`) in Runtime CI and `openspec/specs/architecture-guardrails/spec.md`.
- **Status**: Active in Runtime regression suites and canonical guardrails (`#150`).

### L-013: Shadow Switch Scratch, Stale Slots, and Background Index Waits
<!-- respire-lessons-audit: category=shadow-switch-scratch-slots-and-background-wait -->

- **Symptom**: Candidate jobs left temporary files and stale slots, and a single retained slot could obstruct healthy capacity. Routine indexing could time out while waiting for a model operation. In Client2, a retry could show a previous error, mix target fields, or classify asset verification as a switch. A stale index error could also mask active shadow progress.
- **Root Cause**: Candidate cleanup lacked a separate managed scratch policy and reliable per-slot reporting. Background indexing used a timed wait and retained stale errors. Client2 accepted missing operation IDs, combined fields across records, and inferred switch phases from unrelated foreground work.
- **Guardrail Target**: Validate scratch and clean it after activation. For dead jobs, validate entries regardless of filename and unlink verified links without following them. Remove only verified, private, empty indexes and preserve index aliases. Continue removing safe siblings when an entry must be retained. Publish bounded retained-slot reasons for the current generation and clear old slot data when inspection fails without a report. Keep routine indexing in `waiting_model` and clear stale errors on re-entry.
- **Client2 Rule**: Match operation IDs before consuming errors or settling a switch. Resolve the target from one record and use an explicit phase allowlist. Label the index error under Local Index, keep it on the Overview KPI during active shadow progress, and preserve the foreground activity badge alongside the shadow badge.
- **Status**: Documented in the architecture and UI specs for #163, extending the Runtime API and UI rules for #157.

### L-014: Client2 Dev Updater Repository Migration
<!-- respire-lessons-audit: category=client2-dev-updater-migration -->

- **Symptom**: With dev.32 and dev.33 both listed, dev.31 selected dev.33 and rejected its monorepo artifact URL.
- **Root Cause**: The legacy updater accepted only legacy manifest URLs. The Dev catalog selected the newest release, so listing a bridge did not make older clients install it first.
- **Guardrail Target**: Ship the bridge first with legacy URLs in its manifest and verified monorepo assets. The bridge must accept both URL layouts before the next release switches its manifest to monorepo URLs. Test both upgrade steps and direct users to the official releases page for manual recovery after an identity rejection.
- **Status**: Documented only — not enforced. Release tooling still needs a bridge mode that emits legacy manifest URLs and a check that the bridge ships first. Client2 tests for #159 model the shipped dev.31 URL rule. They verify that the current updater selects dev.33 when both releases are listed, checks SHA-256 with either manifest layout, and provides manual recovery guidance when it rejects an artifact identity.

### L-015: Desktop WindowClosing Shutdown Guard, Scoped Live Telemetry & Zoom-Consistent Quickpanel Fit
<!-- respire-lessons-audit: category=client2-close-hook-telemetry-and-quickpanel -->

- **Symptom**: A `WindowClosing` hook checking only user-triggered `quitting` re-intercepted Wails `App.Quit()`/`cleanup()` during self-update restarts and OS logoff; 1-second telemetry polling mutated shared `ctx.desktop.health` without scope checks and rewrote unchanged card `innerHTML` every second; and mixing `getBoundingClientRect().height` with CSS `zoom` double-scaled tray quickpanel sizing at non-default UI scales.
- **Root Cause**: `cleanup()` closes `d.closing` in `OnShutdown` before closing windows, whereas `quitting` was only set in `quitApp()`; async telemetry lacked a local scope-checked overlay and DOM diff skip; and `getBoundingClientRect()` already includes CSS `zoom` while `offsetHeight`/`scrollHeight` do not.
- **Guardrail Target**: Enforce `shouldInterceptClose()` checking `d.closing` in `TestWindowClosingSkipsDuringShutdown`, cover 1s telemetry scope-race discard, close confirmation actions, and `1.25x` quickpanel sizing/overlay tips in `test-models-e2e.mjs`, and verify `TestDesktopBridgeRoutesLiveTelemetryWindowAndPanelSize` in `client2-ci`.
- **Status**: Active across Client2 Go and Playwright CI suites (`#175`).

### L-016: Headless Credential Scope Creep, OS Read Error Masking & Non-Fatal Custody Sweeps
<!-- respire-lessons-audit: category=headless-linux-credentials-and-custody-sweep -->

- **Symptom**: Implementing headless Linux credential support triggered multi-round review rejections: cross-platform ACL compensation leaked onto Windows and macOS instead of failing closed; `configured_super` and `ReadConfigured` collapsed denied or failed OS reads (`AccessDenied`, `PlatformFailure`, and entry-construction errors) into file fallback; duplicated slot allow-lists omitted `"totp"`; and `?`-wired `.env-custody` sweeps aborted `runtime start`/`stop` and `doctor --fix` when any single sibling entry was malformed.
- **Root Cause**: Linux-only scope boundaries were blurred with layered cross-platform wrappers; keyring error classification and file-fallback rules were duplicated across `unlock.rs`, `host_credentials.rs`, and `super_source.rs`; custody slot validation lived in four separate lists; and best-effort orphan sweeps shared fail-closed error propagation with direct custody reads and writes.
- **Guardrail Target**: Keep `--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` strictly Linux-only without stacked cross-platform compensation (`openspec/specs/cli-and-mcp/spec.md` and `openspec/specs/storage-and-vault/spec.md`); centralize keyring error mapping (`classify_keyring_error`, `entry_provider`, `resolve_configured_super`) and canonical `CUSTODY_SLOTS` (`validate_custody_slot`); return `SweepReport` for non-fatal CLI sweeps while keeping direct slot operations fail-closed; and keep executable proofs (`scripts/e2e/headless-credentials.mjs`, `apps/cli/scripts/test-runtime-private-credentials.py`, `super_source.rs`, `env_custody/tests.rs`, `auth_material.rs`) registered in `openspec/feature-inventory.json`.
- **Status**: Active across `cli-ci`, `runtime-ci`, and cross-platform `compiled` E2E suites (`#173`).

### L-017: Runtime LAN Host Red-Lines, Loopback Dual-Bearer Coexistence & Symlink-Safe Token Persistence
<!-- respire-lessons-audit: category=runtime-lan-redlines-and-loopback-bearer -->

- **Symptom**: Opt-in `--allow-lan` initially left `cli.exec` and `model.configure` callable over `/api/rpc`, exposed `/v1/host/transactions/login` and `PATCH /v1/host/config` (`proxy_url`) to LAN peers, broke loopback callers holding `RSRS_RPC_TOKEN` when `runtime/token` differed, and risked symlink-following writes in `persist_token`.
- **Root Cause**: `legacy_rpc.rs` only gated `runtime.stop` and `core_config.*` as loopback-only; `writes.rs` and `host_config_patch.rs` lacked loopback checks for host credential/proxy mutations; loopback `LocalBearer` checks ignored `RSRS_RPC_TOKEN`; and `persist_token` wrote directly to `runtime/token` without target-only symlink/reparse validation.
- **Guardrail Target**: Enforce `is_loopback_only_method` (`cli.exec`, `model.configure`) in `legacy_rpc.rs`, `403 loopback_required` on `/v1/host/transactions/login` (`writes.rs`) and `proxy_url` patches (`host_config_patch.rs`), dual-bearer (`runtime/token` or `RSRS_RPC_TOKEN`, never `lan_token.hash`) on loopback `LocalBearer` paths (`net_rpc.rs`, `v1/transport.rs`, `runtime_http.rs`), and target-only symlink/reparse checks plus atomic `0600` replacement in `persist_token` (`net_rpc.rs`, `apps/cli/.../rpc.rs`), verified in `runtime-ci` and `cli-ci` (`#188`, `#190`).
- **Status**: Active across `runtime-ci`, `cli-ci`, and `openspec/specs/architecture-guardrails/spec.md` (`#188`, `#190`).
