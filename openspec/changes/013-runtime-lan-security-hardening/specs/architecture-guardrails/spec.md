# Delta Specification: Runtime LAN Security Hardening (Change 013)

## MODIFIED Requirements

### Requirement: Runtime HTTP Transport Opt-In LAN Bind Policy and Token Authentication
Across Linux, macOS, and Windows identically (with no `#[cfg]` divergence between `parse_flags` and `bind_runtime`), `rsrs-runtime` MUST enforce an IPv4-only two-state bind policy:

1. **Default IPv4 loopback mode (`--allow-lan` not set)**: `parse_flags` and `bind_runtime` MUST accept only `localhost` (IPv4 loopback) or a literal IPv4 loopback address (`127.0.0.0/8`), defaulting to `127.0.0.1`. Loopback peers MUST remain token-free at the transport layer.
2. **Opt-in LAN mode (`--allow-lan` set)**: `rsrs-runtime` MUST bind `0.0.0.0:<port>` on a single socket serving loopback peers without a token and non-loopback peers only with a valid LAN token. Combining `--allow-lan` with a non-default `--host` MUST be rejected, while published local `url` fields in `/api/health` and `endpoint.json` MUST remain `http://127.0.0.1:<port>`.
3. **No bare wildcard or IPv6 binds**: Bare `--host 0.0.0.0`, `--host ::`, `--host ::1`, `[::1]`, IPv6-only `localhost`, and arbitrary LAN `--host` overrides MUST be rejected identically on Linux, macOS, and Windows. Windows `GetExtendedTcpTable` lookup remains `AF_INET`-only.
4. **Salted-hash storage, loopback-only lifecycle APIs, local token hardening, and fail-closed startup**: LAN tokens MUST be stored only at `<main_data_dir>/runtime/lan_token.hash` as an irreversible salted hash (symlink-checked, bounded read, `durable::replace_file`). `POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token` MUST be mutex-serialized, MUST require loopback peer, no `Origin` or `Cookie` headers (`403` otherwise), and local `runtime/token` `Authorization: Bearer` auth (`401` otherwise), MUST return `409` when `RSRS_RPC_TOKEN` is set, and MUST emit `Cache-Control: no-store` (`reset` returning plaintext once, `DELETE` immediately invalidating LAN tokens). Loopback `LocalBearer` verification on `/v1/*` and `/api/runtime/unlock` MUST accept either the local `runtime/token` file or `RSRS_RPC_TOKEN` (when set), while NEVER accepting `lan_token.hash`. Local `persist_token` in Runtime and CLI MUST reject symlinks/reparse points on `runtime/` and `runtime/token` (without rejecting OS-level ancestor symlinks) and write `runtime/token` atomically with `0600` permissions on Unix. Resolution precedence for LAN tokens MUST be `RSRS_RPC_TOKEN` (>= 32 chars, no whitespace/control chars), then `<main_data_dir>/runtime/lan_token.hash`. `/api/health` MAY expose optional `lan_enabled` and `lan_token_source` (`"hash"` | `"env"`, omitted when none). Starting with `--allow-lan` without a valid token MUST fail closed BEFORE Windows detach and BEFORE binding `0.0.0.0`.
5. **Running-instance mode mismatch fails explicitly**: If `probe_runtime` detects an active Runtime whose `lan_enabled` differs from `--allow-lan`, `rsrs-runtime` MUST exit non-zero instead of exiting `0`.
6. **Model 1 route boundary, connection-aware `Host`/`Origin`, and hot verification**: Non-loopback requests MUST pass constant-time token verification (`X-respire-Token` or `Authorization: Bearer`, rejecting missing, duplicate, or conflicting headers with `401`) evaluated dynamically without `OnceLock` freezing. `Host` and `Origin` MUST match `stream.local_addr()` (no `localhost` for non-loopback peers), and MCP SSE MUST advertise `stream.local_addr()`. Valid LAN tokens SHALL authorize `/api/health`, `/v1/health`, `/mcp`, `/sse`, `/api/rpc`, `/rpc` (excluding host red-line methods), regular `/v1/*` (including `PATCH /v1/host/config` without `proxy_url`), and the 6 `/v1/*` `owner_routes` (live-rechecked via `RestScope` and `owner_control`), while host red-line endpoints (`POST /api/runtime/lan-token/reset`, `DELETE /api/runtime/lan-token`, `POST /api/runtime/unlock`, `POST /api/runtime/stop`, `/v1/auth/handshake`, `/v1/host/transactions/login`, `/v1/host/transactions/logout`, `PATCH /v1/host/config` containing `proxy_url`, `/api/runtime/private-model/*`, `/api/runtime/private-backup/*`, and `runtime.stop`, `core_config.*`, `cli.exec`, `model.configure` inside `/api/rpc` or `/rpc`) MUST return `403` for non-loopback peers even with a valid LAN token. `--allow-lan` targets trusted LANs or Layer-3 encrypted tunnels (e.g., WireGuard/Tailscale VPN) preserving a non-loopback TCP peer at the Runtime; same-host reverse proxies forwarding over loopback (`127.0.0.1`) MUST NOT be used. `scripts/check-guardrails.mjs` MUST fail if `parse_flags` and `bind_runtime` diverge.

#### Scenario: Legacy RPC cli.exec and model.configure are forbidden from non-loopback peers
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /api/rpc` or `POST /rpc` with method `cli.exec` or `model.configure`
- **THEN** it SHALL return `403` (`loopback required`) and SHALL NOT execute the command

#### Scenario: Loopback /v1/* and unlock accept runtime/token even when RSRS_RPC_TOKEN is set for LAN
- **GIVEN** `rsrs-runtime` is running with `RSRS_RPC_TOKEN` set and a local `runtime/token` file present
- **WHEN** a loopback caller authenticates to `/v1/*` or `POST /api/runtime/unlock` using `Authorization: Bearer <runtime/token>` OR `Authorization: Bearer <RSRS_RPC_TOKEN>`
- **THEN** both loopback credentials SHALL be accepted, while a LAN-only `lan_token.hash` secret SHALL be rejected with `401`

#### Scenario: Host login transaction and proxy_url config patch are forbidden from non-loopback peers
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /v1/host/transactions/login` or sends `PATCH /v1/host/config` containing `proxy_url`
- **THEN** it SHALL return `403` (`loopback_required`), while `PATCH /v1/host/config` updating `language`, `diary_mode`, or `model_mirror` without `proxy_url` SHALL remain allowed

#### Scenario: Local runtime/token persistence rejects target symlinks and writes atomically with 0600 mode
- **GIVEN** a profile directory where `runtime/` or `runtime/token` is replaced by a symlink or reparse point (or does not yet exist on Unix)
- **WHEN** `persist_token` runs in Runtime or CLI
- **THEN** symlinked targets SHALL fail closed without modifying the symlink target, and normal writes SHALL publish `runtime/token` atomically with `0600` permissions on Unix while permitting OS-level ancestor symlinks
