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

### Requirement: [REQ-CLI-005] Windows One-Shot Windowless Autostart & Subprocess Suppression
On Windows, `rsrs runtime supervise --data-dir <root>` MUST act as a one-shot windowless launcher: it MUST NOT bind `KILL_ON_JOB_CLOSE` to the scheduled task console or remain resident in a foreground terminal window; instead, it MUST verify registration ownership, reuse an active owned Runtime or launch `rsrs-runtime serve --supervised` detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, wait for `/api/health` readiness and unlock, and exit `0`. Unlike Unix's resident supervisor retry loop, this Windows one-shot launcher intentionally omits post-exit crash recovery (tracked for follow-up work under `risense-ai/respire#179`). Furthermore, `autostart remove` without `--stop` MUST fail closed when an owned Runtime is actively running, and Windows CLI/Client2 subprocess invocations (`taskkill`, `cmd.exe` hooks, and Client2 `runPluginCommand`) MUST set `CREATE_NO_WINDOW`.

#### Scenario: Windows logon autostart launches Runtime windowlessly and exits
- **GIVEN** an enabled Windows autostart registration for `<root>`
- **WHEN** Task Scheduler invokes `rsrs.exe runtime supervise --data-dir <root>`
- **THEN** `rsrs.exe` SHALL launch `rsrs-runtime.exe serve --supervised` with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, verify readiness, and exit `0` without leaving a console window open or killing the Runtime on exit.

#### Scenario: Autostart remove rejects removal while owned Runtime is running
- **GIVEN** an enabled Windows autostart registration whose one-shot `rsrs.exe` launcher has exited while its owned `rsrs-runtime.exe` is still serving
- **WHEN** the user runs `rsrs runtime autostart remove` without `--stop`
- **THEN** the CLI SHALL detect the running owned Runtime and refuse removal.
