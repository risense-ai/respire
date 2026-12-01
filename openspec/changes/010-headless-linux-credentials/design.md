# Design: Headless Linux Credential Backends & Secret File Support

- Surfaces: `cli-surface`, `runtime-core`

## Credential Backend Selection & Custody

1. **Backend Precedence**:
   - When `--no-keyring` or `RSRS_NO_KEYRING=1` (case-insensitive `1`/`true`/`yes`) is set, select `"env"` on all platforms.
   - Otherwise on Windows/macOS, select `"native"`.
   - Otherwise on Linux, probe non-destructively (read-only `get_password` on a probe slot; `Ok` or `NoEntry` indicates an available backend):
     1. `"secret_service"` if D-Bus Secret Service is reachable.
     2. `"kernel"` (`keyutils`) if reachable, emitting a stderr warning that kernel keyring entries do not persist across reboots and recommending `RSRS_SUPER` or `RSRS_SUPER_FILE`.
     3. `"env"` otherwise, emitting a stderr warning instructing the user to retain the `A3-...` recovery code and supply it via `RSRS_SUPER` or `RSRS_SUPER_FILE`.
2. **Durable Transaction Custody for `"env"`**:
   - Store in-flight slots under `<control_root>/runtime/autostart/.env-custody/<sha256_hex(key)>.slot`. Keys require an allowed prefix (super, pass, login-control, key-control, legacy-secret) and a login- account of at most 128 ASCII alphanumeric or hyphen characters. All env requests require service rsrs.
   - Refuse directory and file symlinks or reparse points. Create the directory with Unix mode 0700; publish create-new .tmp-<uuid> files with mode 0600, sync_all, and rename. Validate opened regular files, owner UID, private permissions, and the 65536-byte bound. Linux uses O_NOFOLLOW | O_NONBLOCK.
   - Temporary UUID names are stable per slot, so the original exclusive operation owner also zero-erases interrupted temporary files on recovery. On Windows, initialize an owner-only directory DACL and verify directory/file ownership and access rules through the OS ACL API before storing factors.
   - Removal first renames the slot to a deterministic retiring path, then zero-overwrites, syncs, and unlinks it. Recovery finishes this explicit deletion phase before reading a factor, so interruption cannot return an erased factor or block HandedOff cleanup. Handoff and rollback retire temporary slots. Public receipts and session.json never contain plaintext factors.
   - Ordinary env session unlock reads only external RSRS_SUPER or Linux RSRS_SUPER_FILE, never transaction custody.
3. **Runtime Validation**:
   - `apps/runtime` continues to reject empty or unknown `keyring_backend` values fail-closed, accepting `"native"`, `"secret_service"`, `"kernel"`, and `"env"` (`"native"` / `"env"` on non-Linux, `"secret_service"` / `"kernel"` / `"env"` on Linux).

## Unattended `RSRS_SUPER_FILE` Resolution

- Direct non-empty `RSRS_SUPER` (including compatibility aliases) takes precedence.
- For an OS backend, use a healthy stored credential before inspecting `RSRS_SUPER_FILE`. Only absent or unavailable OS custody permits environment-file resolution; structural keyring errors remain fatal.
- Env sessions require an externally supplied factor and never read transaction custody files.
- `RSRS_SUPER_FILE` is Linux-only. Non-Linux hosts reject a non-empty setting with `RSRS_SUPER_FILE is supported only on Linux; use RSRS_SUPER or native OS credentials`.
- Open once with `O_NOFOLLOW | O_NONBLOCK`; report ELOOP as `RSRS_SUPER_FILE must not be a symlink`. Validate the opened descriptor: regular file, UID matching `/proc/self`, `mode & 0o077 == 0`, size at most 4096 bytes, then bounded-read valid non-empty UTF-8. Never echo secret contents.
- Explicit keyring opt-out is checked on every selection. Linux OS probing is cached per process, and the selected fallback warning is emitted at most once per process.
- Historical migration accepts only persistent `native` or `secret_service` custody, including migrated-session identity validation. Unbound auth still accepts supported volatile backends.
- `rsrs-runtime` strips `RSRS_SUPER_FILE`, `RESPIRE_SUPER_FILE`, and `ONEMEMORY_SUPER_FILE` at startup.

## Provider & Classification Fallback

- `read_provider_credential` (`apps/cli/crates/client-host/src/host_credentials/unlock.rs`) and `find_credential` (`apps/cli/crates/client-host/src/classification.rs`) treat `Unavailable`, `PlatformFailure`, and `NoStorageAccess` / `AccessDenied` on an earlier backend (`secret_service`) as non-fatal while subsequent backends (`kernel`) remain, failing immediately only on structural errors (`Ambiguous`, `BadEncoding`, `InvalidConfiguration`).
- `load_classify_key` falls back to `DS_API_KEY` / `TYPESAFE_API_KEY` even when no OS keyring backend is reachable.
