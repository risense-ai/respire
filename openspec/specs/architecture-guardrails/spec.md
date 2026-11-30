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
Runtime MUST direct candidate worker cache and temporary paths (`TEMP`, `TMP`, `TMPDIR`, `LOCALAPPDATA`, `APPDATA`, and applicable `XDG_*` variables) into a dedicated, managed `scratch/` child of `ModelJobRoot`, separate from `index/`. Cleanup MUST sweep only verified owner-managed scratch entries and MUST neither traverse reparse points or symbolic links nor remove unknown files outside `scratch/`. Before creating a candidate job, Runtime MUST reclaim verified dead slots `.model-switch-slot-0` through `.model-switch-slot-3`, including legacy jobs without `scratch/`, without sweeping `index/`. If an individual slot fails permission, type, or file validation during reclamation, Runtime MUST retain that slot and its contents untouched while continuing to reclaim and allocate remaining healthy slots. On successful activation, Runtime MUST run scratch cleanup after `commit(true)` and preserve the committed switch if cleanup fails.

On Unix, verified owner-managed scratch may contain single-link regular files, sockets, and FIFOs. Runtime MUST unlink eligible socket and FIFO entries without opening them as data. On Windows, eligible scratch descendants MAY have explicit DACLs. Runtime MUST verify the managed owner and ACL policy, type, and link safety for those entries without requiring an inherited ACE. This tolerance applies to scratch cleanup; index and job-root boundaries remain subject to their own validation.

A bounded slot pool MUST expose retained capacity with a slot identifier and reason for each retained slot. Runtime MUST publish `retained_switch_slots` in `index_status` and doctor diagnostics for the current Runtime generation. Inspection failures MUST be visible in `retained_switch_slots_error`. Reading index status MUST use the recorded diagnostics without waiting for a disk scan.

Routine background indexing MUST stay in `waiting_model` while an active non-background model operation holds it, including beyond 1800 seconds. Runtime MUST clear stale indexing errors when background indexing re-enters `running` or `waiting_model`.

#### Scenario: Reclaim a dead slot before starting another switch
- **GIVEN** a dead candidate job with managed scratch data or a legacy job without `scratch/`, alongside a live slot, a slot containing unknown files, or an unreclaimable slot failing permission or file validation
- **WHEN** Runtime prepares a new candidate job
- **THEN** Runtime MUST reclaim the healthy dead slot where verified cleanup leaves it empty, removing `index/` only if verified and empty, while preserving live slots, unreclaimable slots and their contents, index contents, and unknown files outside `scratch/`, and allocating an available healthy slot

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
