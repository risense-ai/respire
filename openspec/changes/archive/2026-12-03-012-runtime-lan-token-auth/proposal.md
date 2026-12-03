# Change 012: Runtime Opt-In LAN Access (`0.0.0.0`) & Token Authentication

Surfaces: runtime-http, runtime-core

## Why

[Issue #184](https://github.com/risense-ai/respire/issues/184) tracks enabling LAN HTTP access to `rsrs-runtime` with token authentication after PR #182 retired the unwired legacy `ACCESS_TOKEN` / `token_ok` code and established the project-wide IPv4 loopback baseline.

Binding `0.0.0.0:<port>` on explicit opt-in (`--allow-lan`) lets a single socket serve both local loopback callers (`127.0.0.1`, token-free) and LAN callers (non-loopback peers, mandatory token) while preserving strict host red-line isolation and zero breaking changes.

## Goals

- Keep `rsrs-runtime` pinned to IPv4 loopback (`127.0.0.1`, token-free) by default across Linux, macOS, and Windows identically.
- Add explicit opt-in `--allow-lan` so `rsrs-runtime` binds `0.0.0.0:<port>` only when a valid LAN token is configured, failing closed before Windows console detach and before socket bind if missing.
- Provide loopback-only LAN token lifecycle APIs (`POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token`) authenticated identically to `/api/runtime/unlock` (loopback peer + local `runtime/token` Bearer + no `Origin`/`Cookie`), serialized by a mutex, storing only an irreversible salted hash in `<main_data_dir>/runtime/lan_token.hash`, and exposing optional `lan_token_source` (`"hash"` | `"env"`, omitted when none) in `/api/health`.
- Enforce Model 1 endpoint boundaries: valid LAN tokens authorize `/api/health`, `/v1/health`, `/mcp`, `/sse`, `/api/rpc`, `/rpc`, regular `/v1/*`, and the 6 `/v1/*` `owner_routes`, while host red-line endpoints (`lan-token/reset`, `lan-token` revoke, `/api/runtime/unlock`, `/api/runtime/stop`, `/v1/auth/handshake`, `/v1/host/transactions/logout`, `/api/runtime/private-model/*`, `/api/runtime/private-backup/*`) remain strictly loopback-only (`403` for non-loopback peers).
- Keep `health.url` / `endpoint.json["url"]` as `http://127.0.0.1:<port>`, emit `stream.local_addr()` in MCP SSE, hot-verify LAN tokens without `OnceLock` freezing, fail explicitly in `probe_runtime` on mode mismatch, and enforce parser/binder parity in `scripts/check-guardrails.mjs`.

## Non-Goals

- Local CLI `--allow-lan` toggle and token lifecycle commands (tracked in [Issue #186](https://github.com/risense-ai/respire/issues/186); CLI will not implement remote mode).
- Local Client2 Settings toggle and one-time token UI (tracked in [Issue #185](https://github.com/risense-ai/respire/issues/185)).
- Deferred Client2 Remote Runtime Mode via URL and token (tracked in [Issue #187](https://github.com/risense-ai/respire/issues/187)).
- IPv6 (`::1`, `::`) binding or any breaking change to existing routes, `/v1/health`, or local `owner_credential` flows.

## Scope and Delivery

This Wave 1 updates only OpenSpec Change artifacts under `openspec/changes/012-runtime-lan-token-auth/` for Maintainer review. Product code under `apps/` and `scripts/` remains untouched until the Maintainer approves this Change and labels Issue #184 `spec:approved`.

## Compatibility and Acceptance

All existing local loopback workflows (`rsrs-runtime serve`, CLI, Client2, `/v1/health`, and `owner_credential` flows) MUST remain unchanged and backward compatible. Acceptance is defined by [design.md](design.md), [tasks.md](tasks.md), and [the architecture-guardrails delta](specs/architecture-guardrails/spec.md).
