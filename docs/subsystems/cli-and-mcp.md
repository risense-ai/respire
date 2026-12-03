# CLI and MCP

CLI owns user commands, TUI, MCP stdio, OS autostart, installation, and Runtime
supervision. It is a client of Runtime, not another storage or inference server.

## Source of truth

- [CLI entry](../../apps/cli/cli/src/main.rs),
  [command crate](../../apps/cli/crates/commands/src/lib.rs), and
  [help inventory](../../test-cases/cli-e2e/legacy-help-inventory.json)
  define the existing command surface.
- [RPC client](../../apps/cli/crates/commands/src/rpc.rs),
  [OpenAPI discovery](../../apps/cli/crates/commands/src/rpc/api.rs),
  and [MCP server](../../apps/cli/cli/src/mcp.rs) connect commands to Runtime.
- [Autostart supervisor](../../apps/cli/cli/src/autostart/supervise.rs),
  [spawn helpers](../../apps/cli/spawn/src/lib.rs), and
  [credential source](../../apps/cli/crates/client-host/src/host_credentials/super_source.rs)
  own host launch and custody details.

The migration baseline is
`git show origin/main:openspec/specs/cli-and-mcp/spec.md`.

## Runtime paths

A command resolves the current Runtime identity and capabilities, validates its
scope, and dispatches through the supported client transport. Results retain
the command's exit status and JSON envelope. Long operations follow Runtime
receipts and progress rather than transferring state machines into the CLI.

`rsrs mcp` reads framed JSON-RPC on stdio. Tool discovery and calls share the
same policy; calls reach the existing Runtime client path without spawning
another CLI process. HTTP integrations send JSON bodies. Installation and
autostart use verified host-control operations, separately from business requests.

## Failure/compatibility rules

<a id="req-cli-001"></a>
### Requirement: [REQ-CLI-001] Keep the CLI thin

No CLI manifest may depend on `apps/runtime`, `apps/core`, `respire_storage`,
`respire_core_sdk`, `respire_app`, `axum`, or `tiny_http`. Preserve command,
TUI, MCP, autostart, installer, and watchdog functions while keeping business
state in Runtime. Downloads, config changes, and uninstall must not stop Runtime
or write `Paused`. The [guardrail](../../scripts/check-guardrails.mjs) checks
the dependency boundary; behavioral acceptance still requires real commands.

<a id="req-cli-002"></a>
### Requirement: [REQ-CLI-002] Preserve command and output compatibility

Keep existing top-level commands, groups, aliases, options, and JSON output
contracts. The inventory floor remains 80 commands; the checked-in
[legacy help inventory](../../test-cases/cli-e2e/legacy-help-inventory.json)
defines the actual names and help topics. Removing a command requires an
explicitly reviewed product change, not just lowering the count.

The [help checker](../../test-cases/cli-e2e/legacy-help-inventory.mjs) and
[legacy smoke](../../test-cases/cli-e2e/smoke.mjs) test different claims: help
presence alone does not establish complete TUI, injection, flags, or JSON
behavior. Discovery tests also preserve the exact legacy status envelope
(`runtime_discovery_preserves_the_exact_legacy_status_envelope`).

<a id="req-cli-003"></a>
### Requirement: [REQ-CLI-003] Negotiate capabilities, not versions

Use `GET /v1/health` capabilities and the supported legacy health fallback to
select behavior. Never compare Runtime version strings. Missing capability is
different from an authentication, transport, or malformed-response failure.
Unsupported heavy host transactions should require a Runtime upgrade rather
than inventing a local implementation.

Do not retry discovery as legacy after `401`, `403`, transport errors, or a
malformed identity. Recheck the serving instance across discovery and dispatch
(`runtime_discovery_does_not_fall_back_after_auth_or_transport_errors`,
`runtime_discovery_rejects_instance_changes_and_malformed_health`). See the
[discovery tests](../../apps/cli/cli/tests/net_rpc_http/v1_discovery.rs).

<a id="req-cli-004"></a>
### Requirement: [REQ-CLI-004] Preserve MCP and large UTF-8 transport

Use local OpenAPI JSON bodies or `rsrs mcp` stdio for 100 KB+ business payloads,
including on Windows. Never send those bodies through process arguments.
The [MCP tools](../../apps/cli/cli/src/mcp/tools.rs) and
[policy tests](../../apps/cli/cli/src/mcp/tests/permissions.rs) keep discovery and
dispatch consistent (`tools_have_unique_names_and_schema`,
`source_does_not_reinvoke_cli_binary`, `permission_policy_is_shared_and_denies_before_invoke`).

Read-only/off modes and allow/deny policy apply before invocation, not just to
the advertised tool list. Logout, restart, and account changes invalidate stale
serving identity. Use the [plugin transport cases](../../test-cases/plugin-rpc/windows.mjs)
to check exact payload round-trips and platform behavior; a fixture-only MCP
test does not establish compiled Windows acceptance.

<a id="req-cli-005"></a>
### Requirement: [REQ-CLI-005] Keep Linux headless custody explicit

`rsrs keygen --no-keyring`, `RSRS_NO_KEYRING`, `env` custody, `.env-custody`, and
`RSRS_SUPER_FILE` are Linux-only. Linux selects Secret Service, kernel keyring,
then env unless deliberately opting out. Windows and macOS reject env mode and
use native credentials. Do not emulate Linux custody through extra platform
fallbacks.

Follow [storage credential precedence](storage-and-vault.md#req-store-005): direct
`RSRS_SUPER` wins after platform validation, healthy OS custody wins over a file,
and access/structural errors fail closed. Provider keys may use Linux kernel
custody or `DS_API_KEY` / `TYPESAFE_API_KEY` when Secret Service is unavailable;
this does not authorize fallback for a denied configured session credential.

Transaction persistence and recovery require exact receipt-owned slots. Initial
reuse of an unbound env session validates its external factor against the
candidate before persisting custody. Completed or rolled-back flows retire their
temporary factors; public terminal queries do not reissue erased recovery codes.
The [env custody tests](../../apps/cli/crates/client-host/src/host_credentials/super_source/env_custody/tests.rs)
cover recovery ownership (`unverifiable_recovery_records_preserve_slots`,
`retirement_rechecks_journals_and_slot_identity`, `env_custody_is_rejected_off_linux`).

Lifecycle cleanup under the existing takeover lock preserves active and unknown
owners. Invalid entries generate warnings and remain untouched while valid
siblings can be swept. This best-effort sweep is distinct from fail-closed direct
slot access. See the [headless acceptance harness](../../scripts/e2e/headless-credentials.mjs)
and [private-credential checks](../../apps/cli/scripts/test-runtime-private-credentials.py).

<a id="req-cli-006"></a>
### Requirement: [REQ-CLI-006] Windows windowless launch and supervision

On Windows, `rsrs runtime supervise --data-dir <root>` is a one-shot launcher.
Verify registration ownership, reuse an owned Runtime or launch
`rsrs-runtime serve --supervised` with
`CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, wait for readiness/unlock, and
exit successfully. Do not bind the child lifetime to a scheduled-task console
using `KILL_ON_JOB_CLOSE`.

Unlike Unix's resident supervision loop, this Windows launcher does not provide
post-exit crash recovery. Removal without `--stop` fails while an owned Runtime
is serving. Keep `taskkill`, command hooks, and Client2 plugin subprocesses
windowless.

Runtime itself stays a console-subsystem binary. Direct `serve` with an attached
console may detach once unless `--foreground`, the host plugin channel, or the
internal marker applies. Already-windowless launch serves in place. Native
[TCP listener lookup](../../apps/cli/spawn/src/tcp_listener.rs) uses
`GetExtendedTcpTable` with IPv4 instead of spawning `netstat.exe`
(`resolves_bound_loopback_listener_pid`,
`prefers_loopback_over_wildcard_and_ignores_other_interfaces`).

## Local verification

Run from the repository root. Native Windows and Linux custody checks must run
on their respective platforms; a skipped conditional test is not acceptance.

```powershell
node scripts/check-guardrails.mjs
node --test test-cases/cli-e2e/legacy-help-inventory.test.mjs
cargo test --locked --manifest-path apps/cli/Cargo.toml --test net_rpc_http runtime_discovery
cargo test --locked --manifest-path apps/cli/Cargo.toml -p respire mcp::tests
cargo test --locked --manifest-path apps/cli/Cargo.toml -p respire_client_host env_custody
cargo test --locked --manifest-path apps/cli/Cargo.toml -p respire_spawn tcp_listener
go -C apps/client2 test ./internal/host -run 'TestRuntimeStart|TestRuntimeSDKCapabilityNegotiation'
```

For real command, MCP, and injection acceptance, follow the isolated profile and
binary requirements in the [E2E guide](../../test-cases/README.md).
