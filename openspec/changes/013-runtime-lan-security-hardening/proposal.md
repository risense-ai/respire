# Proposal: Change 013 — Runtime LAN Security Hardening

Surfaces: runtime-http, runtime-core, cli-surface
Issue: #189

## Why

Post-merge security auditing of Change 012 (`#184` / `#188`) identified four boundary gaps in `--allow-lan` mode and local token creation that should be resolved before cutting `runtime-v2.0.0-dev.40`:

1. **Legacy RPC host filesystem and SSRF exposure**: `POST /api/rpc` and `POST /rpc` currently allow non-loopback LAN callers to invoke `cli.exec` (which permits arbitrary host file reads/writes such as `export`, `backup`, `bench`, `classify`, `share`, `import`, and `retitle-many`, plus outbound `classify --api-base` requests) and `model.configure` (which mutates host `embedding-profiles.json`).
2. **`RSRS_RPC_TOKEN` loopback collision**: `v1::transport::current_bearer()` and `/api/runtime/unlock` read `net_rpc::read_token()`, which gives `RSRS_RPC_TOKEN` precedence over `<main_data_dir>/runtime/token`. When an operator sets `RSRS_RPC_TOKEN` only for `rsrs-runtime serve --allow-lan`, local loopback callers (Client2/CLI) authenticating with `runtime/token` fail with `401`. Conversely, ignoring `RSRS_RPC_TOKEN` on loopback would break E2E `isolatedEnv` and headless scripts that inject `RSRS_RPC_TOKEN` on both sides.
3. **`/v1/host/*` LAN red-line gaps**: `POST /v1/host/transactions/login` is not restricted to loopback peers (unlike `/v1/host/transactions/logout`), and `PATCH /v1/host/config` allows non-loopback LAN callers to set `proxy_url`, enabling traffic interception or local port probing on the host.
4. **Local `runtime/token` creation race**: `net_rpc::persist_token` in Runtime and CLI writes `runtime/token` with default mode before calling `set_permissions(0o600)` on Unix and does not check `runtime/` or `runtime/token` for symlinks or reparse points.

## What Changes

1. Restrict `cli.exec` and `model.configure` inside `/api/rpc` and `/rpc` to loopback peers (`403 loopback required` for non-loopback peers). LAN callers use `/v1/*` and `/mcp` / `/sse`.
2. Allow loopback Bearer checks in `v1::transport` and `/api/runtime/unlock` to accept either `<main_data_dir>/runtime/token` (or `<data_dir>/runtime/token`) or `RSRS_RPC_TOKEN` when set, while never accepting `lan_token.hash` and keeping `lan-token/*` management strictly bound to `runtime/token` (`409` when `RSRS_RPC_TOKEN` is set).
3. Restrict `POST /v1/host/transactions/login` to loopback peers (`403 loopback_required`), and reject non-loopback `PATCH /v1/host/config` requests that include `proxy_url` (`403 loopback_required`) while preserving `language`, `diary_mode`, and allowlisted `model_mirror` for remote management (`#187`).
4. Harden `persist_token` in both `apps/runtime` and `apps/cli` with target-level (`runtime/` and `runtime/token`) symlink/reparse-point checks and atomic `0600` temp-file replacement without rejecting OS-level ancestor symlinks (such as macOS `/var -> /private/var`).

## Impact & Compatibility

Zero breaking changes for loopback CLI, Client2, plugins, E2E `isolatedEnv` suites, or macOS/Windows temp-directory tests.
