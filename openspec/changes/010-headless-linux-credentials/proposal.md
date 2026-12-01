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
   - Store in-flight account/login/key custody slots strictly in host process memory for `env` transactions instead of writing to `session.json` or failing on D-Bus absence.
2. **Re-enable Linux `kernel` (`keyutils`) fallback**:
   - Remove blanket `backend != "kernel"` bans across `apps/cli` and `apps/runtime` auth/login/key/space/migration checks, while preserving clear volatility warnings and fail-closed validation against unknown or empty backend names.
3. **Unattended server secret file (`RSRS_SUPER_FILE`)**:
   - Support `RSRS_SUPER_FILE=<path>` in host credential resolution (`RSRS_SUPER` > `RSRS_SUPER_FILE` > OS keyring) with fail-closed checks (regular non-symlink file, bounded <= 4096 bytes, owner-only `0600` permissions on Unix, valid non-empty UTF-8).
   - Strip `RSRS_SUPER_FILE` (plus `RESPIRE_SUPER_FILE` / `ONEMEMORY_SUPER_FILE`) at `rsrs-runtime` startup alongside `RSRS_SUPER`.
4. **Fix provider/classification credential fallback**:
   - Allow `read_provider_credential` and `classification::find_credential` / `load_classify_key` to continue to `kernel` and `DS_API_KEY` / `TYPESAFE_API_KEY` env vars when `secret_service` returns `Unavailable` / `PlatformFailure` / `AccessDenied`.
