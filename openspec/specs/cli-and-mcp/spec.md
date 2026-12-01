# CLI, TUI, MCP Stdio & Runtime Supervision

## Requirements

### Requirement: [REQ-CLI-001] Thin Client Isolation (No Server or Storage Crates)
`apps/cli` MUST remain a thin client, TUI, MCP stdio bridge, OS autostart manager, and Runtime installer/watchdog. `apps/cli` manifests MUST NOT depend on `apps/runtime`, `apps/core`, `respire_storage`, `respire_core_sdk`, `respire_app`, `axum`, or `tiny_http`, and MUST NOT stop Runtime or write `Paused` during downloads, config edits, or uninstalls.

#### Scenario: Guardrail rejects server or storage dependency in CLI
- **GIVEN** any `Cargo.toml` under `apps/cli/`
- **WHEN** `scripts/check-guardrails.mjs` inspects manifests
- **THEN** any cross-app path or server/storage crate dependency fails closed.

### Requirement: [REQ-CLI-002] Legacy CLI Command & Flag Compatibility Inventory
`apps/cli` MUST preserve existing `rsrs` top-level commands, subcommand groups, aliases, options, and JSON output contracts tracked in `test-cases/cli-e2e/legacy-help-inventory.json`. Removing or breaking inventoried commands requires an explicit OpenSpec `REMOVED Requirements` change.

#### Scenario: CLI help inventory catches dropped subcommands or flags
- **GIVEN** the canonical command list in `test-cases/cli-e2e/legacy-help-inventory.json`
- **WHEN** `test-cases/cli-e2e/legacy-help-inventory.mjs` and `test-cases/cli-e2e/smoke.mjs` run
- **THEN** every inventoried command, alias, and option remains present and backward compatible.

### Requirement: [REQ-CLI-003] Capability-Driven Negotiation Without Version String Checks
`apps/cli` MUST negotiate features solely via `capabilities` returned by `GET /v1/health` (or legacy health fallback) and MUST NEVER compare Runtime version strings to gate behavior.

#### Scenario: CLI connects to Runtime advertising a subset of capabilities
- **GIVEN** a Runtime response advertising a partial `capabilities` list
- **WHEN** CLI inspects health and dispatches a command
- **THEN** CLI branches strictly on capability presence and degrades cleanly without version parsing.

### Requirement: [REQ-CLI-004] MCP Stdio & Windows Large UTF-8 Transport
`rsrs mcp` stdio and local HTTP OpenAPI transport MUST handle 100 KB+ UTF-8 JSON payloads on Windows without passing business payloads through process command-line arguments, and session/identity checks across logout and restart boundaries MUST fail closed on stale serving Runtime identities.

#### Scenario: Windows large payload travels cleanly over HTTP and MCP
- **GIVEN** a 100 KB+ UTF-8 payload executed on Windows
- **WHEN** `test-cases/plugin-rpc/mcp.mjs`, `test-cases/plugin-rpc/transport.mjs`, and `test-cases/plugin-rpc/windows.mjs` execute
- **THEN** the payload round-trips intact with zero `CreateProcess` argument truncation or quoting corruption.

### Requirement: [REQ-CLI-005] Headless CLI Keygen, Account Custody & Provider Fallback
`rsrs keygen` MUST support `--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` strictly on Linux. Linux selects `secret_service`, then `kernel` (`keyutils`), then `env` unless explicit opt-out selects `env`. Windows and macOS MUST use `"native"` and reject headless env mode fail-closed. Linux transaction factors MAY rest only in private receipt-owned `.env-custody` files; session unlock MUST use external `RSRS_SUPER` or Linux `RSRS_SUPER_FILE`. Provider reads may continue to Linux `kernel` or `DS_API_KEY` / `TYPESAFE_API_KEY` when Secret Service is unavailable.

For session credentials and `ReadConfigured`, direct `RSRS_SUPER` MUST win after rejecting off-Linux env mode. `RSRS_SUPER_FILE` MUST apply only to deliberately selected Linux env sessions (without OS reads) or genuinely absent OS entries/backends (`NoEntry` / `BackendUnavailable`); healthy OS custody MUST win over the file. Without a file factor, `BackendUnavailable` MUST remain an error. For `ReadConfigured` and session reads with one OS backend, denied or failed native/OS reads (`AccessDenied` / `PlatformFailure`) and structural errors MUST fail closed without file fallback or conversion to absence. A single provider classifier maps both entry-construction and password-read errors. `NoStorageAccess` maps to `AccessDenied`, and `PlatformFailure` stays `PlatformFailure`. Both fail closed without `RSRS_SUPER_FILE` fallback for a configured OS backend. Session reads with a recorded OS backend or on Windows/macOS MUST preserve these errors. Historical Linux sessions without backend metadata MUST retain the existing Secret Service-to-kernel scan and inline Vault v4 `secret_key` compatibility when D-Bus is absent.

Transaction persistence and recovery MUST require exact slots, without external RSRS_SUPER or RSRS_SUPER_FILE fallback. Initial reuse of an Unbound env session MUST read only the external factor and validate that it unwraps the candidate before persisting transaction custody.

#### Scenario: Headless `keygen --no-keyring` and provider env fallback without D-Bus
- **GIVEN** a Linux host without a D-Bus Secret Service daemon or invoked with `rsrs keygen --no-keyring`
- **WHEN** the user runs `rsrs keygen --no-keyring` or resolves classification provider keys with `DS_API_KEY` set
- **THEN** `keygen` succeeds with `keyring_backend = "env"` and zero plaintext in `session.json`, and provider key lookup falls back to `DS_API_KEY` instead of aborting on Secret Service unavailability.

#### Scenario: Linux orphan cleanup preserves durable recovery
- **GIVEN** receipt-owned Linux custody under `<control_root>/runtime/autostart/.env-custody/`
- **WHEN** `doctor --fix` or `runtime start` / `runtime stop` sweeps custody while holding the existing `takeover_lock` for `runtime/takeover`
- **THEN** validate opened directory and regular file handles with `libc::O_NOFOLLOW | libc::O_NONBLOCK`, current-user ownership, directory mode 0700, file mode 0600, and bounded reads; use `libc::ELOOP` for symlink errors rather than hand-transcribed architecture constants.
- **AND** slots referenced by `offline-keygen.json`, `key-control.json`, `space-write.json`, `account-results/<operation_id>.registration.json`, or non-retired `account-login-*.json` NEVER expire on a wall-clock timer; unreadable, oversized, unrecognized, or schema-invalid recovery journals preserve all `.slot` files. Only validated pre-custody or terminal records establish no owner.
- **AND** unowned orphaned `.slot` files and orphaned `.tmp-*` files expire after 60 seconds (`ORPHAN_TTL`); immediately before slot retirement, revalidate journals and reopen the slot to confirm its device, inode, and expiry. Sweeps remove `.retiring` files immediately without resuming the operation; ordinary slot access touches only its own slot, retiring path, and write temporary file.
- **AND** The canonical custody slots are `super`, `pass`, `login-control`, `key-control`, `legacy-secret`, and `totp`. Active owners protect all six slots. The best-effort sweep returns a `SweepReport`. It leaves invalid entries untouched and continues with valid siblings. The CLI warns about skipped entries, unverifiable journals, and lock or sweep errors and continues the lifecycle command or doctor repair. Direct slot operations remain fail-closed.
- **AND** writes reject NUL bytes, use unique random per-write temporary filenames, and sync the parent directory after atomic rename; reads reject NUL bytes and never remove an active writer's temporary file.
- **AND** every committed or rolled-back account, login, key, or space flow retires temporary super, password, invite-code, and control slots immediately, including reused env registration custody.
- **AND** unlink before zero-overwriting and syncing the held file handle; this best-effort local cleanup does NOT guarantee erasure from copy-on-write filesystems, SSD wear-leveling, or host snapshots/backups.


#### Scenario: Platform scope rejects layered compensation
- **GIVEN** Windows, macOS, or another non-Linux host
- **WHEN** headless env mode is requested by flag, environment, or a recorded backend
- **THEN** reject it directly as supported only on Linux, use native OS credentials, and create neither env custody nor a session from the rejected request.
- **AND** do not stack cross-platform compensating wrappers, PowerShell ACL layers, or cascading fallback stacks to implement this Linux-only feature.

#### Scenario: Query a committed env key operation after custody retirement
- **GIVEN** a committed Linux env key operation whose temporary custody was retired or expired
- **WHEN** the host queries its original Runtime receipt without private material
- **THEN** Runtime validates the original ownership, current candidate bytes, target, and identity, and returns public terminal status without requiring the retired factors.
- **AND** registration and reset results report `credential_state = "retired"` without reissuing erased recovery codes; pending operations and partial or conflicting custody still fail closed.

### Requirement: [REQ-CLI-006] Windows One-Shot Windowless Autostart & Subprocess Suppression
On Windows, `rsrs runtime supervise --data-dir <root>` MUST act as a one-shot windowless launcher: it MUST NOT bind `KILL_ON_JOB_CLOSE` to the scheduled task console or remain resident in a foreground terminal window; instead, it MUST verify registration ownership, reuse an active owned Runtime or launch `rsrs-runtime serve --supervised` detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, wait for `/api/health` readiness and unlock, and exit `0`. Unlike Unix's resident supervisor retry loop, this Windows one-shot launcher intentionally omits post-exit crash recovery (tracked for follow-up work under `risense-ai/respire#179`). Furthermore, `autostart remove` without `--stop` MUST fail closed when an owned Runtime is actively running, and Windows CLI/Client2 subprocess invocations (`taskkill`, `cmd.exe` hooks, and Client2 `runPluginCommand`) MUST set `CREATE_NO_WINDOW`.

#### Scenario: Windows logon autostart launches Runtime windowlessly and exits
- **GIVEN** an enabled Windows autostart registration for `<root>`
- **WHEN** Task Scheduler invokes `rsrs.exe runtime supervise --data-dir <root>`
- **THEN** `rsrs.exe` SHALL launch `rsrs-runtime.exe serve --supervised` with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, verify readiness, and exit `0` without leaving a console window open or killing the Runtime on exit.

#### Scenario: Autostart remove rejects removal while owned Runtime is running
- **GIVEN** an enabled Windows autostart registration whose one-shot `rsrs.exe` launcher has exited while its owned `rsrs-runtime.exe` is still serving
- **WHEN** the user runs `rsrs runtime autostart remove` without `--stop`
- **THEN** the CLI SHALL detect the running owned Runtime and refuse removal.
