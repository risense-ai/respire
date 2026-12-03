# Delta Specification: Windows Windowless Runtime Detach & Native TCP Listener Lookup (Change 011)

## ADDED Requirements

### Requirement: Windows Windowless Runtime Detach & Native TCP Listener Lookup
`rsrs-runtime` MUST remain a standard console-subsystem binary across platforms; on Windows, when `rsrs-runtime serve` starts with an attached console window (`GetConsoleWindow() != NULL`) without `--foreground`, without `RSRS_HOST_PLUGIN_CHANNEL`, and without an internal detachment marker, it MUST re-launch itself detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` and null stdio (forwarding a single-use boot token if present) and exit `0` immediately. When already launched windowlessly (`GetConsoleWindow() == NULL`), it MUST serve in-process without re-launching. In addition, Windows TCP listener PID lookup in Runtime and CLI MUST use the native Win32 `GetExtendedTcpTable` API inside `respire_spawn` and MUST NOT spawn `netstat.exe`.

#### Scenario: Direct Windows serve with a console window detaches into the background
- **GIVEN** `rsrs-runtime.exe serve` is invoked on Windows with a visible console window and without `--foreground`
- **WHEN** startup reaches the serving entrypoint
- **THEN** `rsrs-runtime.exe` SHALL spawn a detached `CREATE_NO_WINDOW` child carrying the single-use detachment marker and exit `0` immediately.

#### Scenario: Windowless host launch serves in-process without PID drift
- **GIVEN** Client2 or CLI launches `rsrs-runtime.exe serve` with `CREATE_NO_WINDOW` (`GetConsoleWindow() == NULL`)
- **WHEN** `rsrs-runtime.exe` starts
- **THEN** it SHALL NOT re-launch itself, preserving `health.pid == child.pid` and avoiding any console popup.

#### Scenario: Native TCP listener lookup resolves bound loopback port without netstat
- **GIVEN** a local TCP listener bound on `127.0.0.1:<port>` on Windows
- **WHEN** `tcp_listener_pid_on(port)` is queried
- **THEN** it SHALL return `Some(<current_pid>)` via `GetExtendedTcpTable` without spawning `netstat.exe`, and `None` once the listener is closed.

### Requirement: Project-Wide IPv4 Loopback Runtime Bind Contract
Across Linux, macOS, and Windows identically (with no `#[cfg(windows)]` split between parser and binder), `rsrs-runtime` `--host` (`parse_flags`) and `bind_runtime` MUST accept only `localhost` (resolving IPv4 loopback) or literal IPv4 loopback addresses (`127.0.0.1`), rejecting IPv6 (`::1`) and non-loopback addresses at both parse time and bind time with a platform-neutral contract message (future spec-first LAN mode is tracked in `risense-ai/respire#184`). Legacy unwired LAN token plumbing (`ACCESS_TOKEN` / `token_ok`) MUST remain absent while `Host`/`Origin` checks, `/api/runtime/unlock` Bearer authentication, and `v1` local owner credentials remain enforced.

#### Scenario: Non-IPv4-loopback `--host` is rejected identically on all platforms
- **GIVEN** `rsrs-runtime serve` is invoked on Linux, macOS, or Windows with `--host ::1` or `--host 0.0.0.0`
- **WHEN** `parse_flags` and `bind_runtime` validate the host
- **THEN** both SHALL reject the address upfront with an error naming the IPv4 loopback contract, and `scripts/check-guardrails.mjs` SHALL verify that parser and binder remain pinned to `Ipv4Addr`.
