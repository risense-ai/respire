# Delta Specification: Runtime Opt-In LAN Access (`0.0.0.0`) & Token Authentication (Change 012)

## MODIFIED Requirements

### Requirement: Project-Wide IPv4 Loopback Runtime Bind Contract
Replaced by `Runtime HTTP Transport Opt-In LAN Bind Policy and Token Authentication`. Across Linux, macOS, and Windows identically (with no `#[cfg]` divergence between `parse_flags` and `bind_runtime`), `rsrs-runtime` MUST enforce an IPv4-only two-state bind policy:

1. **Default IPv4 loopback mode (`--allow-lan` not set)**: `parse_flags` and `bind_runtime` MUST accept only `localhost` (IPv4 loopback) or a literal IPv4 loopback address (`127.0.0.0/8`), defaulting to `127.0.0.1`. Loopback peers MUST remain token-free at the transport layer.
2. **Opt-in LAN mode (`--allow-lan` set)**: `rsrs-runtime` MUST bind `0.0.0.0:<port>` on a single socket serving loopback peers without a token and non-loopback peers only with a valid LAN token. Combining `--allow-lan` with a non-default `--host` MUST be rejected, while published local `url` fields in `/api/health` and `endpoint.json` MUST remain `http://127.0.0.1:<port>`.
3. **No bare wildcard or IPv6 binds**: Bare `--host 0.0.0.0`, `--host ::`, `--host ::1`, `[::1]`, IPv6-only `localhost`, and arbitrary LAN `--host` overrides MUST be rejected identically on Linux, macOS, and Windows. Windows `GetExtendedTcpTable` lookup remains `AF_INET`-only.
4. **Salted-hash storage, loopback-only lifecycle APIs, and fail-closed startup**: LAN tokens MUST be stored only at `<main_data_dir>/runtime/lan_token.hash` as an irreversible salted hash (symlink-checked, bounded read, `durable::replace_file`). `POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token` MUST be mutex-serialized, MUST require loopback peer, no `Origin` or `Cookie` headers (`403` otherwise), and local `runtime/token` `Authorization: Bearer` auth (`401` otherwise), MUST return `409` when `RSRS_RPC_TOKEN` is set, and MUST emit `Cache-Control: no-store` (`reset` returning plaintext once, `DELETE` immediately invalidating LAN tokens). Resolution precedence MUST be `RSRS_RPC_TOKEN` (>= 32 chars, no whitespace/control chars), then `<main_data_dir>/runtime/lan_token.hash`. `/api/health` MAY expose optional `lan_enabled` and `lan_token_source` (`"hash"` | `"env"`, omitted when none). Starting with `--allow-lan` without a valid token MUST fail closed BEFORE Windows detach and BEFORE binding `0.0.0.0`.
5. **Running-instance mode mismatch fails explicitly**: If `probe_runtime` detects an active Runtime whose `lan_enabled` differs from `--allow-lan`, `rsrs-runtime` MUST exit non-zero instead of exiting `0`.
6. **Model 1 route boundary, connection-aware `Host`/`Origin`, and hot verification**: Non-loopback requests MUST pass constant-time token verification (`X-respire-Token` or `Authorization: Bearer`, rejecting missing, duplicate, or conflicting headers with `401`) evaluated dynamically without `OnceLock` freezing. `Host` and `Origin` MUST match `stream.local_addr()` (no `localhost` for non-loopback peers), and MCP SSE MUST advertise `stream.local_addr()`. Valid LAN tokens SHALL authorize `/api/health`, `/v1/health`, `/mcp`, `/sse`, `/api/rpc`, `/rpc`, regular `/v1/*`, and the 6 `/v1/*` `owner_routes` (live-rechecked via `RestScope` and `owner_control`), while host red-line endpoints (`POST /api/runtime/lan-token/reset`, `DELETE /api/runtime/lan-token`, `POST /api/runtime/unlock`, `POST /api/runtime/stop`, `/v1/auth/handshake`, `/v1/host/transactions/logout`, `/api/runtime/private-model/*`, `/api/runtime/private-backup/*`, and `runtime.stop` / `core_config.*` inside `/api/rpc` or `/rpc`) MUST return `403` for non-loopback peers even with a valid LAN token. `--allow-lan` targets trusted LANs or Layer-3 encrypted tunnels (e.g., WireGuard/Tailscale VPN) preserving a non-loopback TCP peer at the Runtime; same-host reverse proxies forwarding over loopback (`127.0.0.1`) MUST NOT be used. `scripts/check-guardrails.mjs` MUST fail if `parse_flags` and `bind_runtime` diverge.

#### Scenario: Loopback peer served without a token while LAN mode is active
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` (`0.0.0.0:<port>`) and a valid LAN token configured
- **WHEN** a loopback client requests `GET /api/health` on `127.0.0.1:<port>` without a token
- **THEN** it SHALL return `200` with `url` equal to `http://127.0.0.1:<port>` and `lan_enabled: true`

#### Scenario: Non-loopback peer without a token is rejected
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T` configured
- **WHEN** a non-loopback client requests any `/api/*` or `/v1/*` path with admissible `Host` (and `Origin`, if supplied) headers but without a token
- **THEN** it SHALL return `401` before reading the request body or executing the request (while invalid `Host`/`Origin` headers take precedence and return `403`)

#### Scenario: Non-loopback peer with valid LAN token is served across Model 1 routes and MCP SSE
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and salted hash (or `RSRS_RPC_TOKEN`) matching `T`
- **WHEN** a non-loopback client sends `X-respire-Token: T` or `Authorization: Bearer T` with `Host` matching `local_addr()`
- **THEN** `/api/health`, `/sse`, `/mcp`, `/v1/*`, and `/v1/stats` SHALL be authorized (`200` on `/api/health`, `/sse` emitting `http://<local_addr>/mcp`)
- **AND** a wrong, duplicate, or conflicting token SHALL return `401`

#### Scenario: Host red-line endpoints remain loopback-only even with a valid LAN token
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /api/runtime/stop`, `POST /api/runtime/unlock`, `POST /api/runtime/lan-token/reset`, or `DELETE /api/runtime/lan-token`
- **THEN** it SHALL return `403` and SHALL NOT execute the host operation

#### Scenario: Loopback token reset and revoke require local Bearer auth and reject CSRF
- **GIVEN** `rsrs-runtime` is running without `RSRS_RPC_TOKEN` set and local `runtime/token` exists
- **WHEN** a loopback caller sends `POST /api/runtime/lan-token/reset` with valid local `Authorization: Bearer` and no `Origin`/`Cookie`
- **THEN** it SHALL return `200` with `Cache-Control: no-store` and a one-time plaintext token, immediately invalidating any prior LAN token
- **AND** `DELETE /api/runtime/lan-token` with the same local credentials SHALL remove `lan_token.hash` (`204`) so subsequent LAN requests return `401`
- **AND** a loopback reset/revoke missing local Bearer auth SHALL return `401`, while requests carrying `Origin` or `Cookie` SHALL return `403`

#### Scenario: LAN opt-in without a valid token fails closed before detach or bind
- **GIVEN** `--allow-lan` is passed and no valid `RSRS_RPC_TOKEN` or `lan_token.hash` exists
- **WHEN** `rsrs-runtime` starts
- **THEN** it SHALL exit non-zero naming the missing token BEFORE Windows self-detach and SHALL NOT bind `0.0.0.0`

#### Scenario: Starting with conflicting LAN mode against a running Runtime fails explicitly
- **GIVEN** a local Runtime is already serving on `127.0.0.1` with `lan_enabled` unset/false
- **WHEN** `rsrs-runtime serve --allow-lan` is invoked
- **THEN** it SHALL exit non-zero explaining the mode mismatch instead of exiting `0`

#### Scenario: Bare wildcard, IPv6, or non-loopback localhost Host/Origin is refused
- **GIVEN** `--host 0.0.0.0`, `--host ::`, `--host ::1`, or `--host 192.168.1.10` is passed, or a non-loopback client sends `Host: localhost:<port>` or `Origin: http://localhost:<port>` under `--allow-lan`
- **WHEN** `parse_flags`/`bind_runtime` validates the address or `authorize` validates headers
- **THEN** invalid bind hosts SHALL exit with an error and `localhost` headers from non-loopback peers SHALL return `403`

#### Scenario: Parser and binder bind policy cannot drift silently
- **GIVEN** `parse_flags` and `bind_runtime` disagree on accepted `--host` / `--allow-lan` rules
- **WHEN** CI runs `node scripts/check-guardrails.mjs`
- **THEN** the guardrail suite SHALL fail
