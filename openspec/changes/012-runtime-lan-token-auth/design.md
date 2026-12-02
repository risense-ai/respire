# Design: Runtime Opt-In LAN Access (`0.0.0.0`) & Token Authentication

Surfaces: runtime-http, runtime-core

## 1. Shared IPv4 Bind Policy (`127.0.0.1` Default vs `--allow-lan` `0.0.0.0`)

Both `parse_flags` in `apps/runtime/runtime/src/main.rs` and `bind_runtime` in `apps/runtime/crates/commands/src/runtime_http.rs` MUST call a single shared host-policy validator identically on Linux, macOS, and Windows (no `#[cfg]` divergence):

- **Default mode (`--allow-lan` not set)**: `--host` defaults to `127.0.0.1` and accepts only `localhost` (IPv4 loopback) or a literal IPv4 loopback address (`127.0.0.0/8`).
- **LAN opt-in mode (`--allow-lan` set)**: binds `0.0.0.0:<port>`. Combining `--allow-lan` with a non-default `--host` MUST be rejected.
- **Rejected inputs on `--host`**: bare `--host 0.0.0.0`, `--host ::`, `--host ::1`, `[::1]`, IPv6-only `localhost`, and arbitrary LAN IPs MUST be rejected uniformly across platforms with an error pointing LAN callers to `--allow-lan`.
- **Published loopback URL invariant**: When `--allow-lan` binds `0.0.0.0:<actual_port>`, `BoundRuntime.url`, `WEB_URL`, `/api/health["url"]`, and `endpoint.json["url"]` MUST stay `http://127.0.0.1:<actual_port>` (never `http://0.0.0.0:<port>`) so existing local callers (`apps/client2/internal/host/runtime_start.go`, `native_soft_logout`) remain unbroken.
- Windows `GetExtendedTcpTable` (`apps/runtime/spawn/src/tcp_listener.rs`) stays `AF_INET`-only and already matches `127.0.0.1` and `0.0.0.0`.

## 2. Salted-Hash Storage & Loopback-Only LAN Token Lifecycle APIs

- **Single canonical file**: `<main_data_dir>/runtime/lan_token.hash` (`rpc_worker::runtime_dir().join("lan_token.hash")`), format `v1:sha256:<32-hex-salt>:<64-hex-digest>` (`SHA-256(salt_bytes || token_bytes)`), `0600` on Unix, atomically replaced via `respire_spawn::durable::replace_file`, with symlink rejection and bounded read (512 bytes). Plaintext is NEVER written to disk, logs, errors, `/api/health`, or `endpoint.json`.
- **Resolution precedence**: `RSRS_RPC_TOKEN` env var (>= 32 chars, no ASCII whitespace/control chars) -> `<main_data_dir>/runtime/lan_token.hash`. Local `runtime/token` stays untouched.
- **Loopback-only HTTP APIs `POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token`** in `apps/runtime/crates/commands/src/runtime_http.rs` (zero new `rsrs-runtime` CLI subcommands, zero OpenAPI SDK churn):
  - Require `peer.ip().is_loopback()` (`403`), strict loopback `Host` (`403`), NO `Origin` and NO `Cookie` headers (`403`), constant-time `Authorization: Bearer <local runtime/token>` matching `net_rpc::read_token()` (`401`, blocking sandboxed local processes without disk access, aligned with `/api/runtime/unlock`), and empty/`{}` body (`400`).
  - Serialized via a mutex so concurrent calls never misalign persisted hash and returned plaintext.
  - Return `409 Conflict` (`lan_token_managed_by_env`) if `RSRS_RPC_TOKEN` is set.
  - Work before and after Vault unlock (`store_ready == false` or `true`).
  - `POST .../reset`: generates 32 CSPRNG bytes (`rsrs_lan_<64-hex>`), atomically replaces `lan_token.hash`, returns `200 OK` with `Cache-Control: no-store` and `{"token":"rsrs_lan_..."}` once.
  - `DELETE /api/runtime/lan-token`: removes `lan_token.hash` (idempotent if absent), returns `204 No Content` with `Cache-Control: no-store`; non-loopback LAN requests immediately fail closed with `401`.
- **Fail-closed startup + Windows pre-detach preflight**: When `--allow-lan` is passed, validate a valid LAN token source BEFORE `spawn_detached_self` (`apps/runtime/runtime/src/main.rs`) and BEFORE `TcpListener::bind`.
- **Hot verification (no `OnceLock` freeze)**: Verify non-loopback requests dynamically using constant-time `v1::transport::equal_fingerprint`, so resets/revokes take effect immediately without restarting Runtime.

## 3. Health Status Fields & Running-Instance Conflict Detection

- Add optional `lan_enabled` (omitted when `false`) and `lan_token_source` (`"hash"` or `"env"`, omitted when none) to `/api/health` (and optional `lan_enabled` to `endpoint.json`); default payloads stay byte-identical and `/v1/health` OpenAPI schema stays untouched.
- In `rpc_serve::serve` (`apps/runtime/crates/commands/src/rpc_serve/parts/job.rs`), if `probe_runtime()` detects an active Runtime whose `lan_enabled` differs from `--allow-lan`, exit non-zero instead of exiting `0`.

## 4. Model 1 Route Security Matrix & Connection-Aware Admission Gate

Extend `crate::network::Peer` (`apps/runtime/crates/commands/src/network.rs`) with `local: SocketAddr` (`stream.local_addr()`), pass `origin: format!("http://{local}")` to `mcp_http` for `/sse` and `/mcp`, and unify `authorize(request, allow_lan)`:

- **Loopback peer (`peer.ip().is_loopback()`)**: token-free at transport layer; `Host` matches `local` or `localhost:<port>` (`localhost` on `:80`); `Origin` empty, `http://<local>`, or `http://localhost:<port>`.
- **Non-loopback peer (`!peer.ip().is_loopback()`)**: admitted ONLY when `--allow-lan` is active AND a valid LAN token passes strict single-header `Authorization: Bearer <T>` or `X-respire-Token: <T>` (`401` before body read otherwise); `Host` strictly matches `local` and `Origin` (if present) strictly matches `http://<local>` (never `localhost`).
- **Transport trust boundary**: `--allow-lan` targets trusted local networks or Layer-3 encrypted tunnels (such as WireGuard or Tailscale VPN) that preserve a non-loopback TCP peer address at the Runtime. Same-host reverse proxies forwarding over loopback (`127.0.0.1`) MUST NOT be used, because loopback peers bypass LAN token verification and host red-line gates.
- **Model 1 LAN-reachable routes** (with valid LAN token): `/api/health`, `/v1/health`, `/mcp`, `/sse`, `/api/rpc`, `/rpc`, regular `/v1/*` (memories, recall, diary, organize, spaces, sync, models, host config, backups export/import, operations), and the 6 `/v1/*` `owner_routes` (`/v1/grants*`, `/v1/stats`, `/v1/query-log`, `/v1/memories/{id}/reviews`, `/v1/sync/conflicts`).
- **Strictly loopback-only host red-line routes (`403` for non-loopback peers even with valid LAN token)**: `POST /api/runtime/lan-token/reset`, `DELETE /api/runtime/lan-token`, `POST /api/runtime/unlock`, `POST /api/runtime/stop`, `/v1/auth/handshake`, `/v1/host/transactions/logout`, `/api/runtime/private-model/*`, `/api/runtime/private-backup/*`, plus `runtime.stop` and `core_config.*` maintenance methods inside `POST /api/rpc` / `POST /rpc` (`apps/runtime/crates/commands/src/runtime_http/legacy_rpc.rs`).

Use `crate::network::ConnectionPeer` / `LocalAddr` via a router middleware layer so `v1/*.rs` handlers do not need invasive signature churn.

## 5. Additive `/v1/*` `RestScope` & `owner_routes` Live Verification

- Preserve local `runtime/token`, `/v1/health`, `owner_credential` / `handshake`, and existing tests (such as `apps/runtime/crates/commands/src/runtime_http/v1/backup_export_http_tests.rs`).
- Update `v1::transport::RestScope` (`apps/runtime/crates/commands/src/runtime_http/v1/transport.rs`) to distinguish `LocalBearer` vs `LanToken` for live re-verification, and update `has_live_scope()`.
- Add an additive `LanToken` credential branch alongside `NativeLease` in `apps/runtime/crates/commands/src/runtime_http/v1/owner_routes.rs` and `apps/runtime/crates/commands/src/runtime_http/v1/owner_control.rs` (`service_work` dynamically re-verifying the LAN token) without altering `NativeLease` / `owner.recheck()`.
- Upgrade `/api/runtime/unlock` token comparison in `apps/runtime/crates/commands/src/runtime_http.rs` to constant-time.

## 6. Diagnostics & Anti-Drift Guardrail

- Update `RuntimeError::Unauthorized` in `apps/runtime/crates/commands/src/runtime_error.rs` without leaking token values, and update `scripts/check-guardrails.mjs` to enforce parser/binder host-policy parity.
