# Tasks: Headless Linux Credential Backends

- [x] **T10-01** Implement Linux backend selection (`secret_service`, `kernel`, `env`), validated `RSRS_SUPER_FILE` reads with locked libc flags/errors, and private custody with unique temp names, NUL rejection, unlink-before-overwrite, and parent directory sync.
- [x] **T10-02** Accept supported unbound-auth backends while requiring persistent native or Secret Service custody for historical migration.
- [x] **T10-03** Wire keygen keyring opt-out through CLI and host control; reject non-Linux requests before creating maintenance state.
- [x] **T10-04** Support the backend policy in Runtime, scrub secret-file environment aliases, and reject unknown backends.
- [x] **T10-05** Add coverage for secret-file validation, backend selection, transaction custody, and env key generation.
- [x] **T10-06** Retire temporary factors after commit or rollback. Serialize sweeps with the existing `takeover_lock` for `runtime/takeover`; keep ordinary access local to its own paths. Preserve active owners indefinitely and all slots for unreadable, unrecognized, or schema-invalid journals; accept no owner only for validated pre-custody or terminal records. Revalidate journals, device, inode, and expiry immediately before retirement. Sweep unowned slots and temp files after 60 seconds, and retiring files immediately on `doctor --fix` and Runtime start/stop; treat future modification times as unexpired.
- [x] **T10-07** Return authoritative public terminal status after env custody retirement without reissuing erased recovery codes.
- [ ] **T10-08** Run all governance gates and relevant CLI and Runtime tests.
- [ ] **T10-09** Verify Linux two-process auth and key-control recovery with keyring opt-out unset in the second process; confirm child execution and temporary slot cleanup.
- [ ] **T10-10** Verify Linux compiled E2E: 0644 rejection, 0600 start/status/stop, automatic env fallback, redacted diagnostics, timeouts, executable staging, and custody cleanup.
- [ ] **T10-11** Verify unrelated-process orphan cleanup and recovery of record-owned slots older than 24 hours; verify `doctor --fix` with Runtime stopped. Unlinking before overwriting does not guarantee erasure from copy-on-write filesystems, SSDs, or snapshots/backups.
- [ ] **T10-12** Verify Windows and macOS reject both keyring opt-out forms without creating a session, env custody, `maintenance.json`, or `offline-keygen.json`.
