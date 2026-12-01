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

## Strict Linux Boundary and Custody Lifecycle

`--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` are Linux-only. Windows and macOS use `"native"` and reject headless env requests directly. Remove Windows ACL compensation rather than building cross-platform wrappers or cascading fallback stacks.

Linux receipt-owned factors rest in validated owner-only custody files. All commit and rollback paths retire temporary slots, including reused registration slots and invite-code passwords. Subsequent custody access, `doctor --fix`, and `runtime start` / `stop` clean abandoned operations without resumption: slots expire after 15 minutes, orphaned temp files after 60 seconds, and retiring files immediately. Overwriting before unlink is best-effort local cleanup only and does NOT guarantee erasure from copy-on-write filesystems, SSD wear-leveling, or host snapshots/backups.
