# CLI, TUI, MCP Stdio & Runtime Supervision Delta

## ADDED Requirements

### Requirement: [REQ-CLI-005] Headless CLI Keygen, Account Custody & Provider Fallback
`rsrs keygen` MUST accept `--no-keyring` (and honor `RSRS_NO_KEYRING=1`), auto-fallback on Linux from `secret_service` to `kernel` (`keyutils`) or `env` when D-Bus Secret Service is unavailable, keep `"env"` transaction custody strictly in host process memory, and fall back to `kernel` or environment variables (`DS_API_KEY`, `TYPESAFE_API_KEY`) when `secret_service` is unavailable during provider credential reads.

#### Scenario: Headless `keygen --no-keyring` and provider env fallback without D-Bus
- **GIVEN** a Linux host without a D-Bus Secret Service daemon or invoked with `rsrs keygen --no-keyring`
- **WHEN** the user runs `rsrs keygen --no-keyring` or resolves classification provider keys with `DS_API_KEY` set
- **THEN** `keygen` succeeds with `keyring_backend = "env"` and zero plaintext in `session.json`, and provider key lookup falls back to `DS_API_KEY` instead of aborting on Secret Service unavailability.
