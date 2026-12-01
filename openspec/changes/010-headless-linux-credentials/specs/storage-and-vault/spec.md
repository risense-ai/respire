# Storage Authority, Migrations & Vault Compatibility Delta

## MODIFIED Requirements

### Requirement: [REQ-STORE-003] Vault v1-v4 Crypto, Keyring & Profile Continuity
Runtime MUST preserve bit-exact KDF, key-wrapping, OS keyring (`rsrs` service and `keyring_account` aliases), `A3-...` super password, `onememory:*` and `rsrs:*` HKDF domain strings, unmarked legacy ciphertexts, `rsrs:v1:` envelopes, `keys-export`, and `~/.rsrs/` profile layouts without writing plaintext credentials to `session.json`, while accepting `"native"`, `"secret_service"`, `"kernel"`, and `"env"` credential backends and failing closed on unknown backends.

#### Scenario: Legacy Vault v1-v4 repositories unlock without re-encryption
- **GIVEN** golden crypto vectors in `test-cases/fixtures/crypto/`
- **WHEN** Runtime unlocks each Vault version with its original super password
- **THEN** the exact URK unwraps and legacy ciphertexts decrypt cleanly.

## ADDED Requirements

### Requirement: [REQ-STORE-005] Headless Linux Credential Backends & Secret File Support
Host credential management MUST support headless Linux without D-Bus by selecting secret_service, kernel, then env, unless an explicit keyring opt-out selects env first. Cache Linux OS probing and emit at most one fallback warning per process. Historical migration and migrated-session identity MUST require persistent native or secret_service custody.

#### Scenario: Durable transaction recovery without implicit session unlock
- **GIVEN** an interrupted env transaction with a receipt-owned login- account
- **WHEN** another host process resumes the same public candidate
- **THEN** it reads the original factors from private SHA-256-named files under control_root/runtime/autostart/.env-custody, with strict slot-key and rsrs-service validation, symlink/reparse rejection, Unix 0700 directory and 0600 file permissions, owner checks, bounded reads, and atomic synced writes.
- **AND** handoff or rollback zero-overwrites, syncs, and removes temporary slots; ordinary env session unlock reads only external RSRS_SUPER or Linux RSRS_SUPER_FILE.

#### Scenario: Linux secret files fail closed without overriding healthy keyring custody
- **GIVEN** direct RSRS_SUPER, a recorded OS backend, or RSRS_SUPER_FILE
- **WHEN** the host resolves session credentials or ReadConfigured
- **THEN** direct RSRS_SUPER wins; healthy OS custody wins over the file; only absent or unavailable OS custody permits the file.
- **AND** Linux opens the file once with O_NOFOLLOW and O_NONBLOCK, rejects ELOOP as a symlink, and validates opened metadata: regular file, UID matching /proc/self, no group/world permissions, at most 4096 bytes, and bounded non-empty UTF-8 contents without secret leakage.
- **AND** non-Linux rejects a non-empty file setting as supported only on Linux; Runtime strips file environment aliases at startup.
