# Change: Support Headless Linux Credential Backends (`env`, `RSRS_SUPER_FILE`, and `keyutils` Fallback)

- Issue: `risense-ai/respire#172`
- Surfaces: `cli-surface`, `runtime-core`

## Why

V2 turned Linux D-Bus Secret Service (`gnome-keyring-daemon` / `secret-tool`) into a hard prerequisite for `rsrs keygen`, `rsrs register`, `rsrs login`, key rotation/reset, and legacy migration. On headless Linux servers (ECS, Docker, SSH, WSL, or autonomous agent hosts such as Hermes) without a desktop D-Bus session, `rsrs keygen` fails immediately with `host auth credential read failed (Unavailable)` and `keyutils` is explicitly rejected (`offline auth requires a persistent credential backend; the volatile kernel keyring cannot recover this transaction`).

In V1, headless Linux was supported via automatic `keyutils` fallback and `RSRS_SUPER` environment-variable fallback without writing plaintext secrets to `session.json`. Restoring headless support as a first-class capability unblocks server deployments while preserving V2's plaintext-free `session.json` invariant and Host/Runtime isolation.

## What Changes

1. **First-class headless `env` / `--no-keyring` mode**:
   - Add `--no-keyring` to `rsrs keygen` (and `RSRS_NO_KEYRING=1` env support).
   - Auto-select `env` on Linux when neither `secret_service` nor `kernel` (`keyutils`) is available.
   - Store in-flight account/login/key custody in owner-only files under `<control_root>/runtime/autostart/.env-custody/`, named by the SHA-256 slot key, to recover the same transaction across host processes. Retire temporary slots after handoff or rollback; session unlock never reads custody files.
2. **Re-enable Linux `kernel` (`keyutils`) fallback**:
   - Remove blanket `backend != "kernel"` bans across `apps/cli` and `apps/runtime` unbound auth/login/key/space checks, while preserving clear volatility warnings and fail-closed validation against unknown or empty backend names. Historical migration requires persistent `native` or `secret_service` custody and rejects `kernel` and `env`.
3. **Unattended server secret file (`RSRS_SUPER_FILE`)**:
   - Support `RSRS_SUPER_FILE=<path>` in host credential resolution (direct `RSRS_SUPER` > healthy OS keyring > Linux-only `RSRS_SUPER_FILE`) with fail-closed checks (regular non-symlink file, bounded <= 4096 bytes, owner-only `0600` permissions on Unix, valid non-empty UTF-8).
   - Strip `RSRS_SUPER_FILE` (plus `RESPIRE_SUPER_FILE` / `ONEMEMORY_SUPER_FILE`) at `rsrs-runtime` startup alongside `RSRS_SUPER`.
4. **Fix provider/classification credential fallback**:
   - Allow `read_provider_credential` and `classification::find_credential` / `load_classify_key` to continue to `kernel` and `DS_API_KEY` / `TYPESAFE_API_KEY` env vars when `secret_service` returns `Unavailable` / `PlatformFailure` / `AccessDenied`.

A single provider classifier maps both entry-construction and password-read errors. `NoStorageAccess` maps to `AccessDenied`, and `PlatformFailure` stays `PlatformFailure`. Both fail closed without `RSRS_SUPER_FILE` fallback for a configured OS backend.

## Strict Linux Boundary and Custody Lifecycle

`--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` are Linux-only. Windows and macOS use `"native"` and reject headless env requests directly. Remove Windows ACL compensation rather than building cross-platform wrappers or cascading fallback stacks.

Linux receipt-owned factors rest in validated owner-only custody files. Transaction persistence and recovery read only their exact slots; external `RSRS_SUPER` / `RSRS_SUPER_FILE` values never satisfy a missing or retired slot. Initial reuse of an Unbound env session reads only the external factor and verifies that it unwraps the candidate before persisting transaction custody. All commit and rollback paths retire temporary slots, including reused registration slots and invite-code passwords. Record-aware orphan cleanup preserves active `.slot` files referenced by any durable recovery record (`offline-keygen.json`, `key-control.json`, `space-write.json`, `account-results/<operation_id>.registration.json`, or non-retired `account-login-*.json`) without a wall-clock expiry. Unreadable or invalid recovery records fail closed by preserving slots. The canonical custody slots are `super`, `pass`, `login-control`, `key-control`, `legacy-secret`, and `totp`. Active owners protect all six slots. The best-effort sweep returns a `SweepReport`. It leaves invalid entries untouched and continues with valid siblings. The CLI warns about skipped entries, unverifiable journals, and lock or sweep errors and continues the lifecycle command or doctor repair. Direct slot operations remain fail-closed. Unowned orphaned `.slot` files and orphaned `.tmp-*` files expire after 60 seconds (`ORPHAN_TTL`); `doctor --fix` and `runtime start` / `stop` sweep custody while holding the existing `takeover_lock` for `runtime/takeover`, removing `.retiring` files immediately. Ordinary slot access touches only its own slot, retiring path, and write temporary file. Before retiring an expired slot, sweeps revalidate recovery records and the slot's device, inode, and expiry.

Use locked `libc::O_NOFOLLOW | libc::O_NONBLOCK` and `libc::ELOOP`, never hand-transcribed architecture constants. Writes reject NUL bytes, use unique random per-write temp names, atomically rename, and sync the parent directory. Reads reject NUL bytes. Cleanup unlinks before zero-overwriting and syncing the held file handle; this is best-effort local cleanup without erasure guarantees for copy-on-write filesystems, SSD wear-leveling, or snapshots/backups.
