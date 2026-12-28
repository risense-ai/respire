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
`git show 4848d1b:openspec/specs/cli-and-mcp/spec.md`.

## Runtime paths

A command resolves the current Runtime identity and capabilities, validates its
scope, and dispatches through the supported client transport. Results retain
the command's exit status and JSON envelope. Long operations follow Runtime
receipts and progress rather than transferring state machines into the CLI.

Readiness uses the owner's validated numeric loopback endpoint, including its
published port when it differs from the host default.
For a ready store the host checks authenticated loopback `/v1/health` before
accepting keyless startup. With `readiness.v1` the process, account, instance,
generation and selected profile must match. Only local `ready` with migration
`none` permits session-free startup. Sync readiness stays independent and
Runtime returns the outcome of explicit sync. A missing advertised state
stops admission. On first use, a host with no local bearer verifies public
owner identity, creates the local token without replacing a concurrent
winner, then checks private health. Client-only callers need an existing
bearer. Older owners retain legacy session and unlock checks.
MCP checks discovery and policy together on the first frame for each owner
and rechecks after an error or endpoint change.

Native launch grants and owner checks read the serving account through
`VerifiedRuntime::serving_account` and Runtime's fixed private identity reader.
Runtime verifies local library ownership; the host does not infer it from a
cloud user or an anonymous profile fallback. Cloud account and session digests
remain independent private-control bindings. The shared helper transport keeps
its frame bounds, deadline, exact child birth, exit and cleanup checks. During
owned maintenance an open structured library remains locally ready while
dispatch and sync stay paused. Startup does not read cloud inputs for that
library; explicit credential unlock retains its existing validation.

`rsrs mcp` reads framed JSON-RPC on stdio. Tool discovery and calls share the
same policy; calls reach the existing Runtime client path without spawning
another CLI process. HTTP integrations send JSON bodies. Installation and
autostart use verified host-control operations, separately from business requests.

In the Preview draft, `snapshot restore-detached <id> --destination <absolute-directory>`
uses the selected Runtime's owner and source identity to verify a native snapshot.
Runtime creates `detached.db` in an unused directory; it leaves the active library
and binding selected. Existing destinations, relative paths and invalid snapshots
fail. The [isolated snapshot scenario](../../apps/runtime/scripts/preview-library-e2e.py)
exercises create, list, recovery and import through an owned client-only CLI,
then compares full rows with stock read-only SQLite. See the
[CLI instructions](../../apps/cli/README.md) for offline inspection.

## Local recall

The recall command always uses local fast scoring and default legacy fusion; it has no --mode option. Host agent-config and desktop core-config setters reject recall_mode, recall_api_base, recall_model, and recall_fusion with an input error. Startup ignores these historical agent.json fields and passes a null recall_fusion candidate without rewriting the file. Low-level control protocols and frozen fixtures remain unchanged.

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
Runtime owns the [MCP tool catalog and policy](../../apps/runtime/crates/commands/src/runtime_mcp.rs).
The [stdio bridge](../../apps/cli/cli/src/mcp.rs) forwards requests to `POST /mcp`.
Client allow and deny lists can only narrow Runtime permissions. The
[protocol tests](../../apps/cli/cli/tests/mcp_protocol.rs) cover discovery, forced
calls, and continued service after an HTTP failure.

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

## Local LAN serving

`client.json` accepts the boolean `allow_lan` (default `false`). Local Runtime
launch paths, including shared account launches, add `--allow-lan` when enabled; an explicitly selected host
other than `127.0.0.1` keeps its own binding. No configuration file is created
by reading the setting or inspecting status.

Use `rsrs runtime lan token reset` with a running local Runtime to generate a
token. Copy it immediately: the command displays it once and does not persist
plaintext. Management always authenticates with local `runtime/token`, even
when `RSRS_RPC_TOKEN` is set. Requests use literal loopback HTTP without browser
headers or redirects. Environment-managed tokens cannot be reset or revoked;
unset `RSRS_RPC_TOKEN` first. It is never saved in the autostart environment.

`rsrs runtime lan enable` requires an environment token or stored token hash
before changing configuration. The offline check rejects weak environment tokens
and malformed, oversized, or redirected hash files using Runtime's
`v1:sha256:<salt hex>:<digest hex>` format. A stopped managed Runtime requires
a persistent hash because supervision strips `RSRS_RPC_TOKEN`.
`rsrs runtime lan disable` restores loopback serving. A running Runtime belonging to this installation is smoothly restarted
when its LAN state differs. If publication, restart, or verification fails,
the command restores the exact previous configuration, including file absence,
and restarts an owned Runtime again if needed to restore its previous LAN state.
The takeover lock covers probing, publication, restart, verification, and rollback;
concurrent edits are preserved and reported as conflicts. Rollback failures are
reported alongside the original failure.

`rsrs runtime lan status` is read-only and never starts Runtime. It reports
`lan_enabled`, `lan_configured`, `lan_token_source` (`env`, `hash`, `none`,
`invalid`, or `unknown`), and `runtime_running`. `rsrs runtime status` adds the first three
fields at the top level and live LAN fields inside `runtime`. An unreachable
or foreign Runtime has unknown live state; a stopped Runtime reports disabled
and inspects the local token source without following symlinks or reparse points.
A valid environment token takes precedence over the stored hash. Invalid local
token state reports `invalid` without suppressing stopped or configured state.
The legacy `runtime --status` output is unchanged.

`rsrs runtime lan token revoke` revokes the stored token. If LAN is still
configured, disable LAN or reset a new token before admitting new LAN requests.
See [Runtime HTTP and LAN](runtime-http-and-lan.md) for server admission rules.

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
