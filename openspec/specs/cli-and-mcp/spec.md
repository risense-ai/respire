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
`rsrs keygen` MUST accept `--no-keyring` (and honor `RSRS_NO_KEYRING=1`), auto-fallback on Linux from `secret_service` to `kernel` (`keyutils`) or `env` when D-Bus Secret Service is unavailable, keep `"env"` transaction custody strictly in host process memory, and fall back to `kernel` or environment variables (`DS_API_KEY`, `TYPESAFE_API_KEY`) when `secret_service` is unavailable during provider credential reads.

#### Scenario: Headless `keygen --no-keyring` and provider env fallback without D-Bus
- **GIVEN** a Linux host without a D-Bus Secret Service daemon or invoked with `rsrs keygen --no-keyring`
- **WHEN** the user runs `rsrs keygen --no-keyring` or resolves classification provider keys with `DS_API_KEY` set
- **THEN** `keygen` succeeds with `keyring_backend = "env"` and zero plaintext in `session.json`, and provider key lookup falls back to `DS_API_KEY` instead of aborting on Secret Service unavailability.
