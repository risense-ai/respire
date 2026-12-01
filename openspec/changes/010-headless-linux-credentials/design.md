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
2. **Ephemeral Host Custody for `"env"`**:
   - During `keygen`, `register`, `login`, `super-reset`, or `fivekeys` with `backend == "env"`, in-flight custody slots (`super:<alias>`, `pass:<alias>`, `legacy-secret:<alias>`, `login-control:<alias>`, `key-control:<alias>`) are stored in an in-process synchronized map in `respire_client_host`.
   - Plaintext credentials are never written to `session.json`, auth journals, or `offline-keygen.json`.
   - If an `"env"` transaction is interrupted by process exit, the user rolls back or retries cleanly rather than relying on cross-reboot OS keyring persistence.
3. **Runtime Validation**:
   - `apps/runtime` continues to reject empty or unknown `keyring_backend` values fail-closed, accepting `"native"`, `"secret_service"`, `"kernel"`, and `"env"` (`"native"` / `"env"` on non-Linux, `"secret_service"` / `"kernel"` / `"env"` on Linux).

## Unattended `RSRS_SUPER_FILE` Resolution

- Resolution order in host credential loading:
  1. Non-empty `RSRS_SUPER` (with `ONEMEMORY_SUPER` / `RESPIRE_SUPER` compatibility aliases).
  2. Non-empty `RSRS_SUPER_FILE` (with compatibility aliases), validated fail-closed:
     - Must exist, be a regular file (never a symlink or Windows reparse point), and be `<= 4096` bytes.
     - On Unix, permissions must have `mode & 0o077 == 0` (owner-only, e.g. `0600`).
     - Contents must be valid UTF-8 and non-empty after trimming leading/trailing whitespace.
     - Error messages never echo secret file contents.
  3. Recorded OS keyring backend / ephemeral custody slot.
- `rsrs-runtime` strips `RSRS_SUPER_FILE`, `RESPIRE_SUPER_FILE`, and `ONEMEMORY_SUPER_FILE` at process startup in `apps/runtime/runtime/src/main.rs`.

## Provider & Classification Fallback

- `read_provider_credential` (`apps/cli/crates/client-host/src/host_credentials/unlock.rs`) and `find_credential` (`apps/cli/crates/client-host/src/classification.rs`) treat `Unavailable`, `PlatformFailure`, and `NoStorageAccess` / `AccessDenied` on an earlier backend (`secret_service`) as non-fatal while subsequent backends (`kernel`) remain, failing immediately only on structural errors (`Ambiguous`, `BadEncoding`, `InvalidConfiguration`).
- `load_classify_key` falls back to `DS_API_KEY` / `TYPESAFE_API_KEY` even when no OS keyring backend is reachable.
