# Tasks: Change 013 — Runtime LAN Security Hardening

## Wave 1: Resource & OpenSpec (Commit First)

- [x] Author Change 013 `proposal.md`, `design.md`, `tasks.md`, and delta spec under `openspec/changes/013-runtime-lan-security-hardening/`.
- [x] Sync the updated `Runtime HTTP Transport Opt-In LAN Bind Policy and Token Authentication` requirement into `openspec/specs/architecture-guardrails/spec.md`.
- [x] Run `node process/scripts/validate-openspec.mjs`, `node scripts/check-guardrails.mjs`, and `node scripts/check-feature-inventory.mjs` with zero violations.

## Approval Gate

- [x] Obtain Maintainer review and `spec:approved` label on Issue #189 before modifying any product code under `apps/`.

## Wave 2: Implementation, Regression Tests & Independent Verification (Not Part of Wave 1)

- [x] Restrict `cli.exec` and `model.configure` in `apps/runtime/crates/commands/src/runtime_http/legacy_rpc.rs` (`is_loopback_only_method`) to loopback peers (`403 loopback required` for non-loopback peers).
- [x] Update `net_rpc.rs`, `v1/transport.rs`, and `runtime_http.rs` (`/api/runtime/unlock`) so loopback Bearer auth accepts either local `runtime/token` or `RSRS_RPC_TOKEN` (never `lan_token.hash`), while keeping `lan-token/*` management strictly bound to `runtime/token`.
- [x] Restrict `POST /v1/host/transactions/login` (`writes.rs`) and non-loopback `PATCH /v1/host/config` containing `proxy_url` (`host_config_patch.rs`) with `403 loopback_required`.
- [x] Harden `persist_token` in `apps/runtime/crates/commands/src/net_rpc.rs` and `apps/cli/crates/commands/src/rpc.rs` with `runtime/` and `runtime/token` symlink/reparse-point rejection and atomic `0600` temp-file replacement.
- [x] Add unit and integration regression tests covering all four hardening items (including adversarial boundary checks).
- [x] Run `cargo test` in `apps/runtime` and `apps/cli`, plus `validate-openspec.mjs`, `check-guardrails.mjs`, `check-feature-inventory.mjs`, and `check-sync-alignment.mjs`.
- [x] Open PR referencing `Fixes risense-ai/respire#189` and obtain an independent read-only Verifier `PASS` before merging (completed in #190, `5661534`).
