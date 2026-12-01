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
Runtime MUST preserve bit-exact KDF, key-wrapping, OS keyring (`rsrs` service and `keyring_account` aliases), `A3-...` super password, `onememory:*` and `rsrs:*` HKDF domain strings, unmarked legacy ciphertexts, `rsrs:v1:` envelopes, `keys-export`, and `~/.rsrs/` profile layouts without writing plaintext credentials to `session.json`, while accepting `"native"` on Windows and macOS and `"secret_service"`, `"kernel"`, and `"env"` on Linux, and failing closed on unsupported backends.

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
`--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` MUST be strictly Linux-only. Windows and macOS MUST use `"native"` and reject headless env mode fail-closed. Host credential management MUST support headless Linux without D-Bus by selecting secret_service, kernel, then env, unless an explicit keyring opt-out selects env first. Cache Linux OS probing and emit at most one fallback warning per process. Historical migration and migrated-session identity MUST require persistent native or secret_service custody.

#### Scenario: Durable transaction recovery without implicit session unlock
- **GIVEN** an interrupted env transaction with a receipt-owned login- account
- **WHEN** another host process resumes the same public candidate
- **THEN** it reads the original factors from private SHA-256-named files under control_root/runtime/autostart/.env-custody, with strict slot-key and rsrs-service validation, opened-handle symlink rejection, Linux 0700 directory and 0600 file permissions, owner checks, bounded reads, and atomic synced writes.
- **AND** transaction persistence and recovery require exact slots even when external RSRS_SUPER or RSRS_SUPER_FILE matches; initial reuse of an Unbound env session reads only the external factor and validates that it unwraps the candidate.
- **AND** handoff or rollback zero-overwrites, syncs, and removes temporary slots; ordinary env session unlock reads only external RSRS_SUPER or Linux RSRS_SUPER_FILE.

#### Scenario: Linux secret files fail closed without overriding healthy keyring custody
- **GIVEN** direct RSRS_SUPER, a recorded OS backend, or RSRS_SUPER_FILE
- **WHEN** the host resolves session credentials or ReadConfigured
- **THEN** reject off-Linux env mode first; direct RSRS_SUPER wins; healthy OS custody wins over the file. Only deliberately selected Linux env sessions (without OS reads), absent entries (`NoEntry`, including rebooted volatile kernel keyrings), or genuinely absent backends (`BackendUnavailable`) permit RSRS_SUPER_FILE.
- **AND** preserve BackendUnavailable when no file supplies a factor; for ReadConfigured and session reads with one OS backend, denied or failed native/OS reads (`AccessDenied` / `PlatformFailure`) and structural errors (`Ambiguous`, `BadEncoding`, `InvalidConfiguration`) fail closed, never becoming absence or permitting file fallback. A single provider classifier maps both entry-construction and password-read errors. `NoStorageAccess` maps to `AccessDenied`, and `PlatformFailure` stays `PlatformFailure`. Both fail closed without `RSRS_SUPER_FILE` fallback for a configured OS backend. Session reads with a recorded OS backend or on Windows/macOS MUST preserve these errors. Historical Linux sessions without backend metadata MUST retain the existing Secret Service-to-kernel scan and inline Vault v4 `secret_key` compatibility when D-Bus is absent.
- **AND** historical Vault v2/v3 inline super factors retain direct RSRS_SUPER precedence without an irrelevant OS keyring read.
- **AND** Linux opens the file once with O_NOFOLLOW and O_NONBLOCK, rejects ELOOP as a symlink, and validates opened metadata: regular file, UID matching /proc/self, no group/world permissions, at most 4096 bytes, and bounded non-empty UTF-8 contents without secret leakage.
- **AND** non-Linux rejects a non-empty file setting as supported only on Linux; Runtime strips file environment aliases at startup.

#### Scenario: Linux orphan cleanup preserves durable recovery
- **GIVEN** receipt-owned Linux custody under `<control_root>/runtime/autostart/.env-custody/`
- **WHEN** `doctor --fix` or `runtime start` / `runtime stop` sweeps custody while holding the existing `takeover_lock` for `runtime/takeover`
- **THEN** validate opened directory and regular file handles with `libc::O_NOFOLLOW | libc::O_NONBLOCK`, current-user ownership, directory mode 0700, file mode 0600, and bounded reads; use `libc::ELOOP` for symlink errors rather than hand-transcribed architecture constants.
- **AND** slots referenced by `offline-keygen.json`, `key-control.json`, `space-write.json`, `account-results/<operation_id>.registration.json`, or non-retired `account-login-*.json` NEVER expire on a wall-clock timer; unreadable, oversized, unrecognized, or schema-invalid recovery journals preserve all `.slot` files. Only validated pre-custody or terminal records establish no owner.
- **AND** unowned orphaned `.slot` files and orphaned `.tmp-*` files expire after 60 seconds (`ORPHAN_TTL`); immediately before slot retirement, revalidate journals and reopen the slot to confirm its device, inode, and expiry. Sweeps remove `.retiring` files immediately without resuming the operation; ordinary slot access touches only its own slot, retiring path, and write temporary file.
- **AND** The canonical custody slots are `super`, `pass`, `login-control`, `key-control`, `legacy-secret`, and `totp`. Active owners protect all six slots. The best-effort sweep returns a `SweepReport`. It leaves invalid entries untouched and continues with valid siblings. The CLI warns about skipped entries, unverifiable journals, and lock or sweep errors and continues the lifecycle command or doctor repair. Direct slot operations remain fail-closed.
- **AND** writes reject NUL bytes, use unique random per-write temporary filenames, and sync the parent directory after atomic rename; reads reject NUL bytes and never remove an active writer's temporary file.
- **AND** every committed or rolled-back account, login, key, or space flow retires temporary super, password, invite-code, and control slots immediately, including reused env registration custody.
- **AND** unlink before zero-overwriting and syncing the held file handle; this best-effort local cleanup does NOT guarantee erasure from copy-on-write filesystems, SSD wear-leveling, or host snapshots/backups.


#### Scenario: Platform scope rejects layered compensation
- **GIVEN** Windows, macOS, or another non-Linux host
- **WHEN** headless env mode is requested by flag, environment, or a recorded backend
- **THEN** reject it directly as supported only on Linux, use native OS credentials, and create neither env custody nor a session from the rejected request.
- **AND** do not stack cross-platform compensating wrappers, PowerShell ACL layers, or cascading fallback stacks to implement this Linux-only feature.
