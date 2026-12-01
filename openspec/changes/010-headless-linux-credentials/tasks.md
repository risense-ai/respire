# Tasks: Headless Linux Credential Backends

Verification remains open where platform execution is unavailable; implementation alone is not acceptance.

- [x] **T10-01** Add `super_source.rs` in `apps/cli/crates/client-host/src/host_credentials/` implementing `select_auth_backend`, `probe_backend_available`, `is_supported_auth_backend`, `resolve_direct_env_super` and `resolve_env_super` (Linux-only secret files with descriptor ownership, type, permissions and bounded-read validation), and durable private transaction custody for `"env"`.
- [x] **T10-02** Update `host_credentials.rs`, `unlock.rs`, `login.rs`, `key_control.rs`, `space.rs`, `legacy_migration.rs`, `classification.rs`, and `identity.rs` in `apps/cli/crates/client-host/` to accept `"kernel"` and `"env"` for unbound auth, require persistent migration custody, and fix `secret_service` -> `kernel` / env fallback.
- [x] **T10-03** Wire `--no-keyring` on `rsrs keygen` across `apps/cli/crates/commands`, `apps/runtime/crates/commands`, `apps/cli/cli`, and `apps/cli/crates/host-control` (`auth_material.rs`, `login_custody.rs`, `key/material.rs`, `membership.rs`).
- [x] **T10-04** Update `apps/runtime` (`runtime/src/main.rs` env scrubbing, `ownership_keygen.rs`, `space.rs`, `migration.rs`, `migration/credentials.rs`, `migration_material.rs`, `auth.rs`) to accept supported unbound-auth backends while restricting historical migration to `"native"` or `"secret_service"` and failing closed on unknown backends.
- [ ] **T10-05** Add unit tests for `RSRS_SUPER_FILE` validation, backend probing/selection, private transaction custody, and `env` `cold_keygen` / `control_keygen`, and run all governance gates and targeted Rust tests.
- [ ] **T10-06** Verify real two-process Stage::Sent auth recovery and key-control recovery with keyring opt-out unset in the second process; assert child test execution and temporary slot cleanup.
- [ ] **T10-07** Verify compiled E2E Linux 0644 rejection and 0600 start/status/stop, automatic env fallback, non-Linux file rejection and direct environment unlock, redacted diagnostics, timeout reporting, executable staging, and custody cleanup.

## Local verification (2026-12-01, Windows sandbox)

- PASS: CLI and Runtime compiled with unchanged manifests and lockfiles; Runtime client-host 2 tests; Runtime keystore 4 tests; node syntax check and all three governance gates.
- BLOCKED: final CLI client-host run has 16 passing tests and 2 custody tests rejected by the sandbox-injected Windows ACL SID. Both final two-process recovery tests are rejected by the same owner-only ACL check. No sandbox exemption was added.
- BLOCKED: broader Runtime migration tests have 9 passes and 22 failures involving denied Windows registry or file access; the broader host-control run also encounters unavailable native credentials.
- BLOCKED: the Resource-first pre-write gate requires committing updated Resource files; this task explicitly prohibits commits, so no receipt or bypass was created.
- UNTESTED: Linux compiled E2E and Linux-specific unit execution; this host has neither Linux execution nor an installed WSL distribution.
- BLOCKED: Windows compiled headless E2E reaches keygen and reports the owner-only ACL refusal through redacted stdout/stderr diagnostics.
- UNTESTED: CLI offline-keygen terminal-receipt tests cannot compile without CI's frozen RSRS_CONTRACT_FIXTURES snapshot; the client-host and host-control test executables compile successfully.
