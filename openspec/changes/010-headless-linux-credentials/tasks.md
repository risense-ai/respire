# Tasks: Headless Linux Credential Backends

- [ ] **T10-01** Add `super_source.rs` in `apps/cli/crates/client-host/src/host_credentials/` implementing `select_auth_backend`, `probe_backend_available`, `is_supported_auth_backend`, `resolve_env_super` (`RSRS_SUPER` > `RSRS_SUPER_FILE` with symlink/size/Unix-0600 validation), and in-process ephemeral custody for `"env"`.
- [ ] **T10-02** Update `host_credentials.rs`, `unlock.rs`, `login.rs`, `key_control.rs`, `space.rs`, `legacy_migration.rs`, `classification.rs`, and `identity.rs` in `apps/cli/crates/client-host/` to accept `"kernel"` and `"env"` and fix `secret_service` -> `kernel` / env fallback.
- [ ] **T10-03** Wire `--no-keyring` on `rsrs keygen` across `apps/cli/crates/commands`, `apps/runtime/crates/commands`, `apps/cli/cli`, and `apps/cli/crates/host-control` (`auth_material.rs`, `login_custody.rs`, `key/material.rs`, `membership.rs`).
- [ ] **T10-04** Update `apps/runtime` (`runtime/src/main.rs` env scrubbing, `ownership_keygen.rs`, `space.rs`, `migration.rs`, `migration/credentials.rs`, `migration_material.rs`, `auth.rs`) to accept `"kernel"` and `"env"` while failing closed on unknown backends.
- [ ] **T10-05** Add unit tests for `RSRS_SUPER_FILE` validation, backend probing/selection, ephemeral custody, and `env` `cold_keygen` / `control_keygen`, and run all governance gates and Rust test suites.
