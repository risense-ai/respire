# CLI, TUI, MCP Stdio & Runtime Supervision Delta

## ADDED Requirements

### Requirement: [REQ-CLI-005] Headless CLI Keygen, Account Custody & Provider Fallback
`rsrs keygen` MUST support `--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` strictly on Linux. Linux selects `secret_service`, then `kernel` (`keyutils`), then `env` unless explicit opt-out selects `env`. Windows and macOS MUST use `"native"` and reject headless env mode fail-closed. Linux transaction factors MAY rest only in private receipt-owned `.env-custody` files; session unlock MUST use external `RSRS_SUPER` or Linux `RSRS_SUPER_FILE`. Provider reads may continue to Linux `kernel` or `DS_API_KEY` / `TYPESAFE_API_KEY` when Secret Service is unavailable.

#### Scenario: Headless `keygen --no-keyring` and provider env fallback without D-Bus
- **GIVEN** a Linux host without a D-Bus Secret Service daemon or invoked with `rsrs keygen --no-keyring`
- **WHEN** the user runs `rsrs keygen --no-keyring` or resolves classification provider keys with `DS_API_KEY` set
- **THEN** `keygen` succeeds with `keyring_backend = "env"` and zero plaintext in `session.json`, and provider key lookup falls back to `DS_API_KEY` instead of aborting on Secret Service unavailability.

#### Scenario: Linux custody expires even when an interruption is never resumed
- **GIVEN** receipt-owned Linux custody under `<control_root>/runtime/autostart/.env-custody/`
- **WHEN** any subsequent custody access, `doctor --fix`, or `runtime start` / `runtime stop` runs
- **THEN** validate the opened directory and regular file handles with `O_NOFOLLOW | O_NONBLOCK`, current-user ownership, directory mode 0700, file mode 0600, and bounded reads; retire slots aged at least 15 minutes, orphaned `.tmp-*` files aged at least 60 seconds, and `.retiring` files immediately, without resuming the abandoned operation.
- **AND** every committed or rolled-back account, login, key, or space flow retires temporary super, password, invite-code, and control slots immediately, including reused env registration custody.
- **AND** overwriting before unlink is best-effort local cleanup only; it does NOT guarantee erasure from copy-on-write filesystems, SSD wear-leveling, or host snapshots/backups.

#### Scenario: Platform scope rejects layered compensation
- **GIVEN** Windows, macOS, or another non-Linux host
- **WHEN** headless env mode is requested by flag, environment, or a recorded backend
- **THEN** reject it directly as supported only on Linux, use native OS credentials, and create neither env custody nor a session from the rejected request.
- **AND** do not stack cross-platform compensating wrappers, PowerShell ACL layers, or cascading fallback stacks to implement this Linux-only feature.

#### Scenario: Query a committed env key operation after custody retirement
- **GIVEN** a committed Linux env key operation whose temporary custody was retired or expired
- **WHEN** the host queries its original Runtime receipt without private material
- **THEN** Runtime validates the original ownership, current candidate bytes, target, and identity, and returns public terminal status without requiring the retired factors.
- **AND** registration and reset results report `credential_state = "retired"` without reissuing erased recovery codes; pending operations and partial or conflicting custody still fail closed.
