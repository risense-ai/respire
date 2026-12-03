# Design: Change 013 — Runtime LAN Security Hardening

Surfaces: runtime-http, runtime-core, cli-surface
Issue: #189

## 1. Legacy RPC LAN Red-Line (`cli.exec` and `model.configure`)

In `apps/runtime/crates/commands/src/runtime_http/legacy_rpc.rs`, extend `is_loopback_only_method(method: &str)` to reject `"cli.exec"` and `"model.configure"` alongside `"runtime.stop"` and `core_config.*` when `!peer.ip().is_loopback()`, returning `403` (`{"error":"loopback required"}`).

- Loopback callers (CLI, plugins, E2E `007-legacy-rpc`) remain unchanged.
- Non-loopback LAN callers continue to access read-only RPC status/catalog queries (`runtime.status`, `model.catalog`, `model.progress`, `assets.status`, `cli.progress`, `runtime.result`), `/v1/*` typed REST/SSE routes, and `/mcp` / `/sse`.

## 2. Loopback Dual-Credential Coexistence (`runtime/token` or `RSRS_RPC_TOKEN`)

Separate local file token lookup from `RSRS_RPC_TOKEN` in `apps/runtime/crates/commands/src/net_rpc.rs` (e.g., `read_local_token_file() -> Result<Option<String>>` checking `token_path()` then `data_dir()/runtime/token`, plus `read_env_token() -> Option<String>`), while keeping `read_token()` compatible for local RPC clients.

- In `apps/runtime/crates/commands/src/runtime_http/v1/transport.rs`:
  - Update `require_local_bearer_with_lan`, `bearer_is_current`, and `has_live_scope_for` so loopback `LocalBearer` authentication accepts **either** the local `runtime/token` file fingerprint **or** the `RSRS_RPC_TOKEN` env fingerprint (via constant-time `equal_fingerprint`).
  - Record the matched credential fingerprint in `AuthCred::LocalBearer([u8; 32])` (or check against whichever local loopback credential source matched) so live `bearer_is_current` re-verification remains accurate and `has_live_scope_for(true, _)` reports live whenever either local file token or `RSRS_RPC_TOKEN` is present.
  - Never accept `lan_token.hash` for loopback `LocalBearer` or `RestScope`.
- In `apps/runtime/crates/commands/src/runtime_http.rs` (`/api/runtime/unlock`):
  - Accept local `Authorization: Bearer` matching either the local `runtime/token` file or `RSRS_RPC_TOKEN` in constant time, preserving `isolatedEnv` unlock flows and local Client2/CLI `runtime/token` flows when `RSRS_RPC_TOKEN` is only set on `rsrs-runtime serve --allow-lan`.
- `apps/runtime/crates/commands/src/runtime_http/lan_token_api.rs` (`POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token`) remains strictly bound to `runtime/token` only and continues returning `409 lan_token_managed_by_env` when `RSRS_RPC_TOKEN` is set.

## 3. `/v1/host/*` LAN Boundary

- **`POST /v1/host/transactions/login`** (`apps/runtime/crates/commands/src/runtime_http/v1/writes.rs`):
  - Call `super::owner_request::admit_loopback_only(&parts, peer, bound)?;` before `transport::authorize(&parts, peer, bound).await?` so non-loopback peers receive `403` (`loopback_required`), symmetric with `/v1/host/transactions/logout`.
- **`PATCH /v1/host/config`** (`apps/runtime/crates/commands/src/runtime_http/v1/host_config_patch.rs`):
  - After `transport::authorize` and JSON parsing, if `!peer.ip().is_loopback() && fields.contains_key("proxy_url")`, return `403` (`Problem::new(StatusCode::FORBIDDEN, "loopback_required", "Loopback connection required")`).
  - Non-loopback LAN clients may still read `GET /v1/host/config` and update `language`, `diary_mode`, and allowlisted `model_mirror` (preserving future remote management in `#187`).

## 4. Atomic Symlink-Safe `persist_token`

Harden `persist_token(token: &str)` in both `apps/runtime/crates/commands/src/net_rpc.rs` and `apps/cli/crates/commands/src/rpc.rs` with zero `Cargo.toml` changes:

- Inspect only the `runtime/` parent directory (after `create_dir_all`) and the target `runtime/token` path using `fs::symlink_metadata` (handling `NotFound` for the target) to reject symlinks and Windows reparse points (`FILE_ATTRIBUTE_REPARSE_POINT`). Do **not** walk `path.ancestors()` so OS-level temp-dir symlinks (such as macOS `/var -> /private/var`) and Windows runner temp junctions do not break unit tests.
- Write the token to a private temporary file in `runtime/`:
  - In `apps/runtime`: use `tempfile::NamedTempFile::new_in(parent)` (Unix `0600`), `write_all`, `sync_all`, and `respire_spawn::durable::replace_file(&temp_path, &path)`.
  - In `apps/cli`: use `OpenOptions::new().write(true).create_new(true)` (with `.mode(0o600)` via `std::os::unix::fs::OpenOptionsExt` on Unix) on a unique staging path in `runtime/`, `write_all`, `sync_all`, and `respire_spawn::durable::replace_file` (cleaning up the staging file on error).
