# Tasks: Change 012 — Runtime Opt-In LAN Access (`0.0.0.0`) & Token Authentication

## 1. Resource & Spec Proposal (Wave 1)
- [x] Author Change 012 `proposal.md`, `design.md`, `tasks.md`, and delta spec under `openspec/changes/012-runtime-lan-token-auth/`.
- [x] Run `node process/scripts/validate-openspec.mjs`, `node scripts/check-guardrails.mjs`, and `node scripts/check-feature-inventory.mjs` with zero violations.
- [x] Obtain Maintainer approval and `spec:approved` label on Issue #184, then sync `openspec/specs/architecture-guardrails/spec.md` in the first Resource-only commit on Wave 2.

## 2. Runtime Bind Policy, Salted-Hash Token & Lifecycle APIs (Wave 2)
- [x] Extract a shared IPv4 loopback (`127.0.0.1`) vs `--allow-lan` (`0.0.0.0`) policy validator used identically by `parse_flags` (`apps/runtime/runtime/src/main.rs`) and `bind_runtime` (`apps/runtime/crates/commands/src/runtime_http.rs`), keeping `url` pinned to `http://127.0.0.1:<port>` in `--allow-lan` mode (while default loopback mode reflects the actual bound IPv4 loopback address).
- [x] Implement symlink-checked `<main_data_dir>/runtime/lan_token.hash` (`v1:sha256:<salt>:<digest>`, `durable::replace_file`), `RSRS_RPC_TOKEN` precedence, hot constant-time verification (no `OnceLock` freeze), and Windows pre-detach + pre-bind fail-closed validation.
- [x] Add mutex-serialized, loopback-only `POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token` requiring local `runtime/token` Bearer auth, rejecting `Origin`/`Cookie` (`403`), returning `409` when `RSRS_RPC_TOKEN` is set, and returning `Cache-Control: no-store`.
- [x] Add optional `lan_enabled` and `lan_token_source` to `/api/health` (and `lan_enabled` to `endpoint.json`, omitted when `false`/none) and fail explicitly on `probe_runtime` mode mismatch.

## 3. Model 1 Admission Gate & Additive LAN Authorization (Wave 2)
- [x] Extend `crate::network::Peer` (`apps/runtime/crates/commands/src/network.rs`) with `local: SocketAddr` (`stream.local_addr()`) and pass `http://{local}` to `mcp_http` for `/sse` and `/mcp`.
- [x] Restore `HttpRequest.peer`/`local` and `Denied::Token`, unify `authorize()` across `serve_request`, `v1::admit`, and `v1::owner_request::admit_selected` with strict connection-aware `Host`/`Origin` pinning, single-header `Authorization: Bearer` / `X-respire-Token` checks, and `403` loopback-only enforcement on host red-line endpoints (`/api/runtime/stop`, `/api/runtime/unlock`, `lan-token/*`, `handshake`, `logout`, `private-*`, and `runtime.stop` / `core_config.*` in `legacy_rpc.rs`).
- [x] Update `v1::transport::RestScope` and `v1::owner_control::Work` (`owner_routes.rs` / `owner_control.rs`) with additive `LanToken` hot re-verification while preserving all existing local `runtime/token`, `owner_credential`, and `/v1/health` behavior, and upgrade `/api/runtime/unlock` to constant-time comparison.

## 4. Diagnostics, Guardrails & Verification (Wave 2)
- [x] Update `RuntimeError::Unauthorized` in `apps/runtime/crates/commands/src/runtime_error.rs` without leaking token values, and update `scripts/check-guardrails.mjs` to enforce parser/binder host-policy parity.
- [x] Add unit and integration tests covering all scenarios in `openspec/changes/012-runtime-lan-token-auth/specs/architecture-guardrails/spec.md`, run `cargo test` in `apps/runtime` and all governance gates, and hand off to an independent read-only Verifier.
