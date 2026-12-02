# Architecture Guardrails & Code Slimming

## Requirements

### Requirement: Hard Dependency Isolation & Zero-I/O Core Guardrails
CI MUST verify every PR against dependency rules: `apps/core` MUST NOT import filesystem, SQLite, or network I/O crates; `apps/cli` MUST NOT depend on server/storage crates or `apps/runtime`/`apps/core`; `apps/client2` MUST NOT import any SQLite driver.

#### Scenario: SQLite driver re-introduced in Client2
- **GIVEN** a PR adds `github.com/ncruces/go-sqlite3` or any SQLite module to `apps/client2/go.mod`
- **WHEN** CI runs `node scripts/check-guardrails.mjs`
- **THEN** the guardrail check MUST fail and block merge

### Requirement: Code File Line Cap & Monotonic Slimming Ratchet
Every new or refactored source file MUST NOT exceed 600 lines; grandfathered oversized files MUST be tracked under a monotonic decreasing baseline so they never grow larger.

#### Scenario: New oversized Rust or Go module introduced
- **GIVEN** a PR creates a new 750-line file under `apps/runtime/`
- **WHEN** CI checks file size limits
- **THEN** CI MUST fail and instruct the author to split by domain

### Requirement: Single-Pass Streaming Model Verification & Lock-Free Runtime Operations
Model download and cold loading MUST execute at most 1 full-file byte-level SHA-256 pass, CPU-owned profiles MUST NOT require redundant `.onnx` files alongside `.ort`, and Runtime MUST stay running without `Paused` during downloads, non-active uninstalls, and config writes.

#### Scenario: Online uninstall of an inactive model
- **GIVEN** Runtime is serving with active model `m3`
- **WHEN** the user uninstalls inactive model `bge-small` via CLI or Client2
- **THEN** the client SHALL verify safety via `GET /v1/models/active-assets` and remove the directory online without stopping Runtime or writing `Paused`

### Requirement: Quiet-Idle Status Polling, Incremental Diary Indexing & Bounded Background CPU
Read-only status and inspection RPCs (`status`, `memory-revision`, context queries, and read-only `doctor`, `query-log`, and `model` queries) MUST NOT wake background indexing or flip `retrieval_index` into `scheduled`/`running`. Routine background diary readiness checks MUST use fail-closed SQL/metadata checks (`diary::index_missing`) without reading or SHA-256 hashing every on-disk `core-index` artifact, and background diary updates MUST skip unchanged historical diary sources and no-op prune write transactions. Default background CPU inference threads MUST stay bounded to `(cores / 2).clamp(1, 6)` so high-core hosts retain foreground headroom while preserving explicit `RSRS_INTRA_THREADS` overrides (`1..=16`) and single-threaded foreground inference.

#### Scenario: Idle desktop status polling does not trigger a background SHA-256 loop
- **GIVEN** Runtime is serving a populated library whose diary cache metadata matches the active generation
- **WHEN** a client repeatedly polls read-only `status` or inspection RPCs
- **THEN** Runtime MUST NOT invoke `kick_index()` on read-only inspection RPCs, and routine `diary::index_missing` checks SHALL perform zero on-disk `core-index` artifact reads while still failing closed on corrupt or mismatched caches

#### Scenario: Single diary append performs incremental work under bounded background CPU threads
- **GIVEN** a multi-diary library where one diary entry is updated on a 20-logical-core CPU host without `RSRS_INTRA_THREADS` set
- **WHEN** the background index worker runs `diary::rebuild_incremental_with_progress`
- **THEN** unchanged historical diaries SHALL skip decryption, `index_ready` hashing, and redundant write transactions, no-op prune transactions SHALL be skipped, and default background intra-op threads SHALL resolve to `6` while foreground inference remains `1`

### Requirement: Shadow Switch Scratch Cleanup, Stale Slot Reclamation, and Non-Blocking Background Indexing Wait
Runtime MUST direct candidate worker cache and temporary paths (`TEMP`, `TMP`, `TMPDIR`, `LOCALAPPDATA`, `APPDATA`, and applicable `XDG_*` variables) into a dedicated, managed `scratch/` child of `ModelJobRoot`, separate from `index/`. On successful activation, Runtime MUST run scratch cleanup after `commit(true)` and preserve the committed switch if cleanup fails. Before creating a candidate job, Runtime MUST reclaim verified dead slots `.model-switch-slot-0` through `.model-switch-slot-3`, including legacy jobs without `scratch/`. In a verified dead job root, cleanup MUST validate entries by ownership, filesystem identity, type, and applicable permissions, regardless of filename. Runtime MUST remove `index/` only after verifying its identity, private permissions or ACL, and emptiness. Cleanup MUST preserve aliases of the index entry and MUST never recurse into `index/`.

On Unix, cleanup MAY unlink same-owner, same-device regular files, including files without write bits, as well as symbolic links, sockets, and FIFOs. Cleanup MUST preserve directories writable by other users through the Unix other-write mode bit. On Linux, cleanup MUST reject a directory when both mount IDs are available and differ. If `statx` reports `ENOSYS` or omits a mount ID, cleanup MUST rely on the existing device check. On Windows, eligible files and directories MAY have explicit DACLs that pass the managed ACL policy. Cleanup MAY unlink verified same-volume writable files and non-read-only reparse points using handles opened without following reparse points. Cleanup MUST preserve Windows read-only files. On both platforms, cleanup MUST unlink eligible hardlinks without altering the remaining links or their contents and MUST never traverse symbolic links or reparse points. Cleanup MUST preserve device nodes, unverified entries, and unexpected entries directly in a slot directory.

On Windows, live post-activation cleanup (`remove_empty`) and stale-slot reclamation both intentionally use `verify_managed_base` for swept entries without requiring `INHERITED_ACE`, because DirectML/D3D shader caches write explicit DACLs (Issue #163).

Reclamation MUST skip each unremovable entry and continue in a single pass. This can remove verifiable scratch entries before Runtime retains the slot because an unremovable entry or non-empty index remains. A slot retained after verified entries were removed MUST report that it was partially swept. Runtime MUST skip a slot whose directory permissions, ACL, or type cannot be verified and continue with healthy slots.

A bounded slot pool MUST expose retained capacity with a slot identifier and reason for each retained slot. An entry failure reason MUST include at most eight entries and a count of any omitted failures. Runtime MUST publish `retained_switch_slots` in `index_status` and doctor diagnostics for the current Runtime generation. When entries disappear during a scan, Runtime MUST report their count as `retained_switch_slots_skipped` in `index_status` and include the count in doctor or claim failure details as applicable. A successful shadow switch MUST include `reclaim_skipped` in its result. Inspection failures MUST be visible in `retained_switch_slots_error`. A failed inspection without a reclaim report MUST clear the previous slot list and skipped count. Reading index status MUST use the recorded diagnostics without waiting for a disk scan.

Routine background indexing MUST stay in `waiting_model` while an active non-background model operation holds it, including beyond 1800 seconds. Runtime MUST clear stale indexing errors when background indexing re-enters `running` or `waiting_model`.

#### Scenario: Reclaim a dead slot before starting another switch
- **GIVEN** a dead candidate job with managed scratch data or a legacy job without `scratch/`, alongside a live slot or a slot with unsafe entries or a non-empty index
- **WHEN** Runtime prepares a new candidate job
- **THEN** Runtime MUST reclaim the healthy dead slot where verified cleanup leaves it empty and allocate an available healthy slot. It MUST preserve live slots and any retained entries, including non-empty indexes, while continuing to remove eligible entries from verified dead jobs.

#### Scenario: Retained slots remain visible while healthy capacity is available
- **GIVEN** a bounded switch pool contains an unreclaimable slot and a healthy slot
- **WHEN** Runtime claims the healthy slot and later reports index or doctor status
- **THEN** the retained slot and its reason remain visible, and any inspection failure is reported separately

#### Scenario: Scratch cleanup fails after activation
- **GIVEN** the candidate worker exits and activation succeeds with `commit(true)`
- **WHEN** scratch cleanup encounters an unsafe or undeletable entry
- **THEN** Runtime MUST leave the committed model serving and preserve the unsafe or undeletable entry

#### Scenario: Background indexing waits through a long model operation
- **GIVEN** routine background indexing has a stale error and a non-background model operation remains active for more than 1800 seconds
- **WHEN** background indexing re-enters `waiting_model` and later resumes in `running`
- **THEN** it MUST stay in `waiting_model` until the operation releases it, without timing out at 1800 seconds, and clear stale errors on both transitions

### Requirement: Lossless SQLite Backward Compatibility & Atomic Migration
`apps/runtime` MUST remain 100% backward compatible with existing 1.x SQLite databases: authoritative tables (`memories`, `meta`, `sync_*`, `review_history`, `access_grants`, `query_log`, `skill_runs`, `entry_audit`) MUST evolve expand-only, upgrades MUST create an atomic SQLite online backup before running single-transaction migrations and `PRAGMA quick_check`, unversioned 1.x databases (`user_version = 0`) MUST bridge seamlessly to monotonic `PRAGMA user_version`, and opening a database with a newer `user_version` MUST fail closed.

#### Scenario: Upgrading a legacy 1.x SQLite database on first start
- **GIVEN** a sanitized legacy 1.x SQLite `.db` fixture containing encrypted `memories`, pending `sync_outbox` rows, `review_history`, `access_grants`, and `user_version = 0`
- **WHEN** the new `apps/runtime` opens the database and runs startup migration
- **THEN** Runtime SHALL write a pre-migration backup file, complete migration atomically with `PRAGMA quick_check` passing, preserve 100% of existing memories and pending sync records, stamp the target `user_version`, and restart idempotently on subsequent boots

#### Scenario: Older Runtime encounters a newer database schema version
- **GIVEN** a SQLite database whose `PRAGMA user_version` is higher than the running Runtime binary supports
- **WHEN** Runtime attempts to open the database
- **THEN** Runtime MUST fail closed without modifying the database and return an explicit upgrade-required error

### Requirement: Super-Password, Vault v1–v4 & Legacy Ciphertext Compatibility
`apps/runtime` MUST preserve bit-exact KDF, key-wrapping, OS keyring, and AEAD decryption compatibility for existing Vault `v1`, `v2`, `v3`, and `v4` repositories (including `A3-...` super passwords, both `onememory:*` and `rsrs:*` HKDF domain strings, `PBKDF2-SHA256` 210k super KDF & 100k auth hashing, unmarked legacy ciphertexts, and `rsrs:v1:` envelopes).

#### Scenario: Existing super password unlocks and decrypts a legacy Vault v1–v4 repository
- **GIVEN** golden Vault `v1`, `v2`, `v3`, and `v4` fixtures (`session.json` + wrapped URK + `A3-...` / super password + `onememory:*` and `rsrs:*` ciphertexts)
- **WHEN** the new `apps/runtime` unlocks each repository with the original super password
- **THEN** Runtime SHALL unwrap the exact URK and decrypt existing memories without requiring re-encryption or breaking login/auth hashes

#### Scenario: OS keyring and legacy auth-salt continuity
- **GIVEN** an existing user profile under `~/.rsrs/` or `accounts/<name>/` with OS keyring credentials under service `rsrs` (or `keyring_account` aliases)
- **WHEN** the upgraded Runtime and CLI read or unlock the profile
- **THEN** existing keyring entries, `keys-export`, and `--super` overrides SHALL remain functional without writing plaintext secrets to disk

### Requirement: Zero User-Feature Reduction During Code Slimming
Code slimming across `apps/core`, `apps/runtime`, `apps/cli`, and `apps/client2` MUST eliminate only dead/duplicated code and relocate state machines out of thin clients—preserving 100% of existing user-facing capabilities.

#### Scenario: Slimming preserves all user-facing capabilities
- **GIVEN** completed `CARD-013`–`CARD-016` refactoring PRs
- **WHEN** feature-parity E2E checks run across CLI, TUI, MCP, IDE `inject`, and all 16 Client2 screens
- **THEN** every existing user workflow (accounts/spaces/grants, diary, organize, session-import, sync/conflict recovery, model install/switch/online-uninstall, GPU/CPU selection) SHALL operate cleanly without removed features

### Requirement: Strict Platform Boundaries & No Layered Compensating Fallbacks
Features MUST stay within their declared target platform. Outside that scope, reject requests directly and fail closed instead of stacking cross-platform compensating wrappers, PowerShell ACL layers, or multi-layer cascading fallback stacks.

#### Scenario: Linux-only headless credentials requested on another platform
- **GIVEN** headless env credentials are scoped strictly to Linux
- **WHEN** Windows or macOS receives `--no-keyring`, `RSRS_NO_KEYRING`, an `"env"` backend, or `RSRS_SUPER_FILE`
- **THEN** reject the unsupported request directly and use native OS credentials; do not emulate Linux custody with ACL wrappers or layered fallback stacks.

### Requirement: Windows Windowless Runtime Detach & Native TCP Listener Lookup
`rsrs-runtime` MUST remain a standard console-subsystem binary across platforms; on Windows, when `rsrs-runtime serve` starts with an attached console window (`GetConsoleWindow() != NULL`) without `--foreground`, without `RSRS_HOST_PLUGIN_CHANNEL`, and without an internal detachment marker, it MUST re-launch itself detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` and null stdio (forwarding a single-use boot token if present) and exit `0` immediately. When already launched windowlessly (`GetConsoleWindow() == NULL`), it MUST serve in-process without re-launching. In addition, Windows TCP listener PID lookup in Runtime and CLI MUST use the native Win32 `GetExtendedTcpTable` API inside `respire_spawn` and MUST NOT spawn `netstat.exe`.

#### Scenario: Direct Windows serve with a console window detaches into the background
- **GIVEN** `rsrs-runtime.exe serve` is invoked on Windows with a visible console window and without `--foreground`
- **WHEN** startup reaches the serving entrypoint
- **THEN** `rsrs-runtime.exe` SHALL spawn a detached `CREATE_NO_WINDOW` child carrying the single-use detachment marker and exit `0` immediately.

#### Scenario: Windowless host launch serves in-process without PID drift
- **GIVEN** Client2 or CLI launches `rsrs-runtime.exe serve` with `CREATE_NO_WINDOW` (`GetConsoleWindow() == NULL`)
- **WHEN** `rsrs-runtime.exe` starts
- **THEN** it SHALL NOT re-launch itself, preserving `health.pid == child.pid` and avoiding any console popup.

#### Scenario: Native TCP listener lookup resolves bound loopback port without netstat
- **GIVEN** a local TCP listener bound on `127.0.0.1:<port>` on Windows
- **WHEN** `tcp_listener_pid_on(port)` is queried
- **THEN** it SHALL return `Some(<current_pid>)` via `GetExtendedTcpTable` without spawning `netstat.exe`, and `None` once the listener is closed.

### Requirement: Runtime HTTP Transport Opt-In LAN Bind Policy and Token Authentication
Across Linux, macOS, and Windows identically (with no `#[cfg]` divergence between `parse_flags` and `bind_runtime`), `rsrs-runtime` MUST enforce an IPv4-only two-state bind policy:

1. **Default IPv4 loopback mode (`--allow-lan` not set)**: `parse_flags` and `bind_runtime` MUST accept only `localhost` (IPv4 loopback) or a literal IPv4 loopback address (`127.0.0.0/8`), defaulting to `127.0.0.1`. Loopback peers MUST remain token-free at the transport layer.
2. **Opt-in LAN mode (`--allow-lan` set)**: `rsrs-runtime` MUST bind `0.0.0.0:<port>` on a single socket serving loopback peers without a token and non-loopback peers only with a valid LAN token. Combining `--allow-lan` with a non-default `--host` MUST be rejected, while published local `url` fields in `/api/health` and `endpoint.json` MUST remain `http://127.0.0.1:<port>`.
3. **No bare wildcard or IPv6 binds**: Bare `--host 0.0.0.0`, `--host ::`, `--host ::1`, `[::1]`, IPv6-only `localhost`, and arbitrary LAN `--host` overrides MUST be rejected identically on Linux, macOS, and Windows. Windows `GetExtendedTcpTable` lookup remains `AF_INET`-only.
4. **Salted-hash storage, loopback-only lifecycle APIs, local token hardening, and fail-closed startup**: LAN tokens MUST be stored only at `<main_data_dir>/runtime/lan_token.hash` as an irreversible salted hash (symlink-checked, bounded read, `durable::replace_file`). `POST /api/runtime/lan-token/reset` and `DELETE /api/runtime/lan-token` MUST be mutex-serialized, MUST require loopback peer, no `Origin` or `Cookie` headers (`403` otherwise), and local `runtime/token` `Authorization: Bearer` auth (`401` otherwise), MUST return `409` when `RSRS_RPC_TOKEN` is set, and MUST emit `Cache-Control: no-store` (`reset` returning plaintext once, `DELETE` immediately invalidating LAN tokens). Loopback `LocalBearer` verification on `/v1/*` and `/api/runtime/unlock` MUST accept either the local `runtime/token` file or `RSRS_RPC_TOKEN` (when set), while NEVER accepting `lan_token.hash`. Local `persist_token` in Runtime and CLI MUST reject symlinks/reparse points on `runtime/` and `runtime/token` (without rejecting OS-level ancestor symlinks) and write `runtime/token` atomically with `0600` permissions on Unix. Resolution precedence for LAN tokens MUST be `RSRS_RPC_TOKEN` (>= 32 chars, no whitespace/control chars), then `<main_data_dir>/runtime/lan_token.hash`. `/api/health` MAY expose optional `lan_enabled` and `lan_token_source` (`"hash"` | `"env"`, omitted when none). Starting with `--allow-lan` without a valid token MUST fail closed BEFORE Windows detach and BEFORE binding `0.0.0.0`.
5. **Running-instance mode mismatch fails explicitly**: If `probe_runtime` detects an active Runtime whose `lan_enabled` differs from `--allow-lan`, `rsrs-runtime` MUST exit non-zero instead of exiting `0`.
6. **Model 1 route boundary, connection-aware `Host`/`Origin`, and hot verification**: Non-loopback requests MUST pass constant-time token verification (`X-respire-Token` or `Authorization: Bearer`, rejecting missing, duplicate, or conflicting headers with `401`) evaluated dynamically without `OnceLock` freezing. `Host` and `Origin` MUST match `stream.local_addr()` (no `localhost` for non-loopback peers), and MCP SSE MUST advertise `stream.local_addr()`. Valid LAN tokens SHALL authorize `/api/health`, `/v1/health`, `/mcp`, `/sse`, `/api/rpc`, `/rpc` (excluding host red-line methods), regular `/v1/*` (including `PATCH /v1/host/config` without `proxy_url`), and the 6 `/v1/*` `owner_routes` (live-rechecked via `RestScope` and `owner_control`), while host red-line endpoints (`POST /api/runtime/lan-token/reset`, `DELETE /api/runtime/lan-token`, `POST /api/runtime/unlock`, `POST /api/runtime/stop`, `/v1/auth/handshake`, `/v1/host/transactions/login`, `/v1/host/transactions/logout`, `PATCH /v1/host/config` containing `proxy_url`, `/api/runtime/private-model/*`, `/api/runtime/private-backup/*`, and `runtime.stop`, `core_config.*`, `cli.exec`, `model.configure` inside `/api/rpc` or `/rpc`) MUST return `403` for non-loopback peers even with a valid LAN token. `--allow-lan` targets trusted LANs or Layer-3 encrypted tunnels (e.g., WireGuard/Tailscale VPN) preserving a non-loopback TCP peer at the Runtime; same-host reverse proxies forwarding over loopback (`127.0.0.1`) MUST NOT be used. `scripts/check-guardrails.mjs` MUST fail if `parse_flags` and `bind_runtime` diverge.

#### Scenario: Loopback peer served without a token while LAN mode is active
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` (`0.0.0.0:<port>`) and a valid LAN token configured
- **WHEN** a loopback client requests `GET /api/health` on `127.0.0.1:<port>` without a token
- **THEN** it SHALL return `200` with `url` equal to `http://127.0.0.1:<port>` and `lan_enabled: true`

#### Scenario: Non-loopback peer without a token is rejected
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T` configured
- **WHEN** a non-loopback client requests any `/api/*` or `/v1/*` path with admissible `Host` (and `Origin`, if supplied) headers but without a token
- **THEN** it SHALL return `401` before reading the request body or executing the request (while invalid `Host`/`Origin` headers take precedence and return `403`)

#### Scenario: Non-loopback peer with valid LAN token is served across Model 1 routes and MCP SSE
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and salted hash (or `RSRS_RPC_TOKEN`) matching `T`
- **WHEN** a non-loopback client sends `X-respire-Token: T` or `Authorization: Bearer T` with `Host` matching `local_addr()`
- **THEN** `/api/health`, `/sse`, `/mcp`, `/v1/*`, and `/v1/stats` SHALL be authorized (`200` on `/api/health`, `/sse` emitting `http://<local_addr>/mcp`)
- **AND** a wrong, duplicate, or conflicting token SHALL return `401`

#### Scenario: Host red-line endpoints remain loopback-only even with a valid LAN token
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /api/runtime/stop`, `POST /api/rpc` (`runtime.stop`), `POST /api/runtime/unlock`, `POST /api/runtime/lan-token/reset`, or `DELETE /api/runtime/lan-token`
- **THEN** it SHALL return `403` and SHALL NOT execute the host operation

#### Scenario: Loopback token reset and revoke require local Bearer auth and reject CSRF
- **GIVEN** `rsrs-runtime` is running without `RSRS_RPC_TOKEN` set and local `runtime/token` exists
- **WHEN** a loopback caller sends `POST /api/runtime/lan-token/reset` with valid local `Authorization: Bearer` and no `Origin`/`Cookie`
- **THEN** it SHALL return `200` with `Cache-Control: no-store` and a one-time plaintext token, immediately invalidating any prior LAN token
- **AND** `DELETE /api/runtime/lan-token` with the same local credentials SHALL remove `lan_token.hash` (`204`) so subsequent LAN requests return `401`
- **AND** a loopback reset/revoke missing local Bearer auth SHALL return `401`, while requests carrying `Origin` or `Cookie` SHALL return `403`

#### Scenario: LAN opt-in without a valid token fails closed before detach or bind
- **GIVEN** `--allow-lan` is passed and no valid `RSRS_RPC_TOKEN` or `lan_token.hash` exists
- **WHEN** `rsrs-runtime` starts
- **THEN** it SHALL exit non-zero naming the missing token BEFORE Windows self-detach and SHALL NOT bind `0.0.0.0`

#### Scenario: Starting with conflicting LAN mode against a running Runtime fails explicitly
- **GIVEN** a local Runtime is already serving on `127.0.0.1` with `lan_enabled` unset/false
- **WHEN** `rsrs-runtime serve --allow-lan` is invoked
- **THEN** it SHALL exit non-zero explaining the mode mismatch instead of exiting `0`

#### Scenario: Bare wildcard, IPv6, or non-loopback localhost Host/Origin is refused
- **GIVEN** `--host 0.0.0.0`, `--host ::`, `--host ::1`, or `--host 192.168.1.10` is passed, or a non-loopback client sends `Host: localhost:<port>` or `Origin: http://localhost:<port>` under `--allow-lan`
- **WHEN** `parse_flags`/`bind_runtime` validates the address or `authorize` validates headers
- **THEN** invalid bind hosts SHALL exit with an error and `localhost` headers from non-loopback peers SHALL return `403`

#### Scenario: Parser and binder bind policy cannot drift silently
- **GIVEN** `parse_flags` and `bind_runtime` disagree on accepted `--host` / `--allow-lan` rules
- **WHEN** CI runs `node scripts/check-guardrails.mjs`
- **THEN** the guardrail suite SHALL fail

#### Scenario: Legacy RPC cli.exec and model.configure are forbidden from non-loopback peers
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /api/rpc` or `POST /rpc` with method `cli.exec` or `model.configure`
- **THEN** it SHALL return `403` (`loopback required`) and SHALL NOT execute the command

#### Scenario: Loopback /v1/* and unlock accept runtime/token even when RSRS_RPC_TOKEN is set for LAN
- **GIVEN** `rsrs-runtime` is running with `RSRS_RPC_TOKEN` set and a local `runtime/token` file present
- **WHEN** a loopback caller authenticates to `/v1/*` or `POST /api/runtime/unlock` using `Authorization: Bearer <runtime/token>` OR `Authorization: Bearer <RSRS_RPC_TOKEN>`
- **THEN** both loopback credentials SHALL be accepted, while a LAN-only `lan_token.hash` secret SHALL be rejected with `401`

#### Scenario: Host login transaction and proxy_url config patch are forbidden from non-loopback peers
- **GIVEN** `rsrs-runtime` is running with `--allow-lan` and a valid LAN token `T`
- **WHEN** a non-loopback client sends `Authorization: Bearer T` to `POST /v1/host/transactions/login` or sends `PATCH /v1/host/config` containing `proxy_url`
- **THEN** it SHALL return `403` (`loopback_required`), while `PATCH /v1/host/config` updating `language`, `diary_mode`, or `model_mirror` without `proxy_url` SHALL remain allowed

#### Scenario: Local runtime/token persistence rejects target symlinks and writes atomically with 0600 mode
- **GIVEN** a profile directory where `runtime/` or `runtime/token` is replaced by a symlink or reparse point (or does not yet exist on Unix)
- **WHEN** `persist_token` runs in Runtime or CLI
- **THEN** symlinked targets SHALL fail closed without modifying the symlink target, and normal writes SHALL publish `runtime/token` atomically with `0600` permissions on Unix while permitting OS-level ancestor symlinks
