# Storage Authority, Migrations & Vault Compatibility

## Requirements

### Requirement: [REQ-STORE-001] Single SQLite Writer Authority in Runtime
Only `apps/runtime` may open or mutate SQLite databases. `apps/core` MUST remain pure in-memory with zero filesystem, SQLite, or network I/O crates, and neither `apps/cli` nor `apps/client2` may open `.db` files directly.

#### Scenario: Dependency checks enforce pure Core and single Runtime SQLite owner
- **GIVEN** `apps/core/`, `apps/cli/`, and `apps/client2/` build manifests
- **WHEN** `scripts/check-guardrails.mjs` and `scripts/check-core-dependencies.mjs` execute
- **THEN** zero forbidden I/O or SQLite crates exist outside `apps/runtime`.

### Requirement: [REQ-STORE-002] Expand-Only Schema & Atomic Lossless 1.x Migration
Authoritative tables (`memories`, `memory_chunks`, `meta`, `sync_*`, `review_history`, `access_grants`, `query_log`, `query_feedback`, `skill_runs`, `entry_audit`, `recall_pairs`, `core_artifacts`) MUST evolve expand-only. Legacy 1.x migrations MUST create an atomic `<db>.bak-pre-v<N>-<ts>` SQLite online backup, run migrations with `PRAGMA quick_check` in one transaction, advance `PRAGMA user_version` monotonically, and fail closed on newer unknown schema versions.

#### Scenario: Legacy 1.x database migrates losslessly with pre-migration backup
- **GIVEN** sanitized legacy 1.x fixtures in `test-cases/fixtures/db/`
- **WHEN** Runtime opens and migrates the database
- **THEN** an atomic backup is created, all memories and `sync_outbox` rows remain intact, and restarts are idempotent.

### Requirement: [REQ-STORE-003] Vault v1–v4 Crypto, Keyring & Profile Continuity
Runtime MUST preserve bit-exact KDF, key-wrapping, OS keyring (`rsrs` service and `keyring_account` aliases), `A3-...` super password, `onememory:*` and `rsrs:*` HKDF domain strings, unmarked legacy ciphertexts, `rsrs:v1:` envelopes, `keys-export`, and `~/.rsrs/` profile layouts without writing plaintext credentials to `session.json`.

#### Scenario: Legacy Vault v1–v4 repositories unlock without re-encryption
- **GIVEN** golden crypto vectors in `test-cases/fixtures/crypto/`
- **WHEN** Runtime unlocks each Vault version with its original super password
- **THEN** the exact URK unwraps and legacy ciphertexts decrypt cleanly.

### Requirement: [REQ-STORE-004] Fail-Closed Config, State & Owner-Credential Verification
Unreadable, unparseable, or tampered config, state, and owner-credential files MUST fail closed as unknown/rejected rather than defaulting to empty or trusting symlinked/unverified directories.

#### Scenario: Corrupted or unverified owner credential fails closed
- **GIVEN** a tampered or symlink-redirected owner-credential or config path
- **WHEN** Runtime validates owner identity or loads configuration
- **THEN** access is rejected fail-closed without silently falling back to empty state.

### Requirement: [REQ-STORE-005] Headless Linux Credential Backends & Secret File Support
Host credential management MUST support headless Linux environments without D-Bus Secret Service by falling back from `secret_service` to `kernel` (`keyutils`) and `env` (`--no-keyring` / `RSRS_NO_KEYRING=1`), and MUST support `RSRS_SUPER_FILE` with fail-closed regular-file, symlink, bounded-size, and Unix `0600` permission checks while `rsrs-runtime` strips `RSRS_SUPER_FILE` at startup.

#### Scenario: Headless Linux `env` backend and `RSRS_SUPER_FILE` fail-closed validation
- **GIVEN** a host environment with `RSRS_SUPER_FILE` pointing to a regular `0600` file (or an insecure/symlinked file)
- **WHEN** the host resolves unlock credentials or validates `env` / `kernel` auth material
- **THEN** valid `0600` secret files supply the super password without writing plaintext to `session.json`, while symlinks, oversized files, or group/world-readable files fail closed without leaking secret bytes.
