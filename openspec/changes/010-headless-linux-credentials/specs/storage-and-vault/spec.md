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
Host credential management MUST support headless Linux environments without D-Bus Secret Service by falling back from `secret_service` to `kernel` (`keyutils`) and `env` (`--no-keyring` / `RSRS_NO_KEYRING=1`), and MUST support `RSRS_SUPER_FILE` with fail-closed regular-file, symlink, bounded-size, and Unix `0600` permission checks while `rsrs-runtime` strips `RSRS_SUPER_FILE` at startup.

#### Scenario: Headless Linux `env` backend and `RSRS_SUPER_FILE` fail-closed validation
- **GIVEN** a host environment with `RSRS_SUPER_FILE` pointing to a regular `0600` file (or an insecure/symlinked file)
- **WHEN** the host resolves unlock credentials or validates `env` / `kernel` auth material
- **THEN** valid `0600` secret files supply the super password without writing plaintext to `session.json`, while symlinks, oversized files, or group/world-readable files fail closed without leaking secret bytes.
