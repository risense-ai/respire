# Design: Headless Linux Credential Backends & Secret File Support

- Surfaces: `cli-surface`, `runtime-core`

## Credential Backend Selection & Custody

1. **Backend Precedence**:
   - When `--no-keyring` or `RSRS_NO_KEYRING=1` (case-insensitive `1`/`true`/`yes`) is set, select `"env"` only on Linux; reject these requests on Windows and macOS with a supported-only-on-Linux error.
   - Otherwise on Windows/macOS, select `"native"`.
   - Otherwise on Linux, probe non-destructively (read-only `get_password` on a probe slot; `Ok` or `NoEntry` indicates an available backend):
     1. `"secret_service"` if D-Bus Secret Service is reachable.
     2. `"kernel"` (`keyutils`) if reachable, emitting a stderr warning that kernel keyring entries do not persist across reboots and recommending `RSRS_SUPER` or `RSRS_SUPER_FILE`.
     3. `"env"` otherwise, emitting a stderr warning instructing the user to retain the `A3-...` recovery code and supply it via `RSRS_SUPER` or `RSRS_SUPER_FILE`.
2. **Durable Transaction Custody for `"env"`**:
   - Store in-flight slots under `<control_root>/runtime/autostart/.env-custody/<sha256_hex(key)>.slot`. Keys require an allowed prefix (super, pass, login-control, key-control, legacy-secret, totp) and a login- account of at most 128 ASCII alphanumeric or hyphen characters. All env requests require service rsrs.
   - Refuse directory and file symlinks through opened Linux handles. Create the directory with Unix mode 0700; publish create-new .tmp-<uuid> files with mode 0600, sync_all, and rename. Validate opened regular files, owner UID, private permissions, and the 65536-byte bound. Linux uses locked `libc::O_NOFOLLOW | libc::O_NONBLOCK` and `libc::ELOOP`, never hand-transcribed architecture constants.
   - Temporary UUID names are unique per write, so readers never delete an active writer's temporary file. Reject NUL bytes on reads and writes; sync the parent directory after publication. Validate the opened directory handle with O_NOFOLLOW | O_NONBLOCK, is_dir, current UID, and owner-only mode; apply opened-handle type, size, ownership, and mode checks to files.
   - Removal first renames the slot to a deterministic retiring path, tolerating concurrent NotFound results, then unlinks before zero-overwriting and syncing the held file handle. Recovery finishes this explicit deletion phase before reading a factor, so interruption cannot return an erased factor or block HandedOff cleanup. Handoff and rollback retire temporary slots. Public receipts and session.json never contain plaintext factors.
   - Ordinary env session unlock and initial reuse of an Unbound env session read only external RSRS_SUPER or Linux RSRS_SUPER_FILE, never transaction custody; reused material must unwrap the candidate. Transaction persistence and recovery read only exact slots, so external factors cannot satisfy missing or retired custody.
3. **Runtime Validation**:
   - `apps/runtime` continues to reject empty or unknown `keyring_backend` values fail-closed, accepting `"native"`, `"secret_service"`, `"kernel"`, and `"env"` (`"native"` only on non-Linux, `"secret_service"` / `"kernel"` / `"env"` on Linux).

## Unattended `RSRS_SUPER_FILE` Resolution

- Direct non-empty `RSRS_SUPER` (including compatibility aliases) takes precedence.
- For an OS backend, use a healthy stored credential before inspecting `RSRS_SUPER_FILE`. Only an absent entry (`NoEntry`, including a rebooted volatile kernel keyring) or genuinely absent backend (`BackendUnavailable`) permits the file; preserve `BackendUnavailable` if no file supplies a factor.
- For `ReadConfigured` and session reads with one OS backend, denied or failed native/OS reads (`AccessDenied`, `PlatformFailure`) and structural errors (`Ambiguous`, `BadEncoding`, `InvalidConfiguration`) fail closed, never becoming absence or permitting file fallback. A single provider classifier maps both entry-construction and password-read errors. `NoStorageAccess` maps to `AccessDenied`, and `PlatformFailure` stays `PlatformFailure`. Both fail closed without `RSRS_SUPER_FILE` fallback for a configured OS backend. Session reads with a recorded OS backend or on Windows/macOS MUST preserve these errors. Historical Linux sessions without backend metadata MUST retain the existing Secret Service-to-kernel scan and inline Vault v4 `secret_key` compatibility when D-Bus is absent.
- Deliberately selected Linux env sessions require an external `RSRS_SUPER` or `RSRS_SUPER_FILE` factor and never read OS keyrings or transaction custody files. Historical Vault v2/v3 inline super factors retain direct-environment precedence without an irrelevant OS read.
- `RSRS_SUPER_FILE` is Linux-only. Non-Linux hosts reject a non-empty setting with `RSRS_SUPER_FILE is supported only on Linux; use RSRS_SUPER or native OS credentials`.
- Open once with `O_NOFOLLOW | O_NONBLOCK`; report ELOOP as `RSRS_SUPER_FILE must not be a symlink`. Validate the opened descriptor: regular file, UID matching `/proc/self`, `mode & 0o077 == 0`, size at most 4096 bytes, then bounded-read valid non-empty UTF-8. Never echo secret contents.
- Explicit keyring opt-out is checked on every selection. Linux OS probing is cached per process, and the selected fallback warning is emitted at most once per process.
- Historical migration accepts only persistent `native` or `secret_service` custody, including migrated-session identity validation. Unbound auth still accepts supported volatile backends.
- `rsrs-runtime` strips `RSRS_SUPER_FILE`, `RESPIRE_SUPER_FILE`, and `ONEMEMORY_SUPER_FILE` at startup.

## Provider & Classification Fallback

- `read_provider_credential` (`apps/cli/crates/client-host/src/host_credentials/unlock.rs`) and `find_credential` (`apps/cli/crates/client-host/src/classification.rs`) treat `Unavailable`, `PlatformFailure`, and `NoStorageAccess` / `AccessDenied` on an earlier backend (`secret_service`) as non-fatal while subsequent backends (`kernel`) remain, failing immediately only on structural errors (`Ambiguous`, `BadEncoding`, `InvalidConfiguration`).
- `load_classify_key` falls back to `DS_API_KEY` / `TYPESAFE_API_KEY` even when no OS keyring backend is reachable.

## Strict Platform Scope and At-Rest Cleanup

`--no-keyring`, `RSRS_NO_KEYRING`, `"env"` custody, `.env-custody`, and `RSRS_SUPER_FILE` are strictly Linux-only. Windows and macOS use `"native"` and fail closed outside this scope. Do not add stacked cross-platform compensating wrappers, PowerShell ACL layers, or cascading fallback stacks.

Linux custody is an explicit at-rest boundary, not persistent session credential storage. Every commit and rollback path retires temporary account, login, key, and space factors, including reused registration slots and invite-code passwords. `doctor --fix` and `runtime start` / `stop` sweep abandoned custody under the existing `takeover_lock`, verified against `runtime/takeover`; ordinary slot operations touch only their own slot, retiring path, and write temporary file. Before each expired `.slot` retirement, revalidate all recovery journals and reopen the slot to confirm the same device, inode, and expiry. A sweep retires each slot to a fresh path so an invalid sibling cannot block cleanup or be overwritten. Validated active owners in `offline-keygen.json`, `key-control.json`, `space-write.json`, `account-results/<operation_id>.registration.json`, and `account-login-*.json` protect their slots indefinitely. Unreadable, unrecognized, or schema-invalid journals preserve all `.slot` files; only validated pre-custody or terminal records establish no owner. Active owners protect all six slots. The best-effort sweep returns a `SweepReport`. It leaves invalid entries untouched and continues with valid siblings. The CLI warns about skipped entries, unverifiable journals, and lock or sweep errors and continues the lifecycle command or doctor repair. Direct slot operations remain fail-closed. Unowned `.slot` and orphaned `.tmp-*` files expire after 60 seconds (`ORPHAN_TTL`); sweeps remove `.retiring` files immediately.

Unlinking before overwriting is best-effort local cleanup only and does NOT guarantee erasure from copy-on-write filesystems, SSD wear-leveling, or host snapshots/backups.

## Public Results After Env Retirement

Committed Linux env key queries do not require erased transaction factors. Runtime still verifies the original operation owner, locked identity, exact current candidate bytes, digest, and target before returning public terminal status. It omits the issued reset code when private material is absent; the CLI reports `credential_state = "retired"` and does not recreate credentials. Pending effects, private completion, and partial or conflicting custody continue to require their original material. Committed registration queries likewise omit fully retired env factors after validating the target against the original public candidate. Users must retain the recovery code returned at commit; erased codes cannot be reissued by a later query.
