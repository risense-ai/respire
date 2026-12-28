# Storage and Vault

Runtime owns authoritative data and account/space transactions. Hosts supply
credentials through the established control boundary; Core receives data and
callbacks without opening a database or discovering files itself.

## Source of truth

The [structured SQLite proposal](../../openspec/changes/adopt-plaintext-local-sqlite/proposal.md)
defines the Preview candidate after #359. The requirements here describe the shipped path.
The [acceptance matrix](../../openspec/changes/adopt-plaintext-local-sqlite/acceptance.md)
tracks the evidence needed to change that path.

| Current rule | Candidate transition | Gate |
| --- | --- | --- |
| REQ-STORE-001 | Runtime keeps first-party SQLite ownership and all supported writes. External readers get a stable read-only view. | M21 and M25 |
| REQ-STORE-002 | Preserve original encrypted values and pending effects. Replace capture triggers atomically with equivalent version-aware behavior after verified backup. | M22 and M24 |
| REQ-STORE-003 | Keep original factors for legacy conversion and cloud use. Fresh and converted local spaces open independently of Vault. | M23 and M25 |
| REQ-STORE-004 and REQ-STORE-005 | Retain identity checks, recovery and credential custody. Unknown ownership blocks conversion and binding. | M24 through M26 |

- [Local storage](../../apps/runtime/crates/storage/src/transport/local.rs),
  [startup schema](../../apps/runtime/crates/storage/src/transport/local/startup_schema.rs),
  and [migration backup](../../apps/runtime/crates/storage/src/transport/local/migration_backup.rs)
  define persistence and upgrade ordering.
- [Runtime crypto](../../apps/runtime/crates/crypto/src/lib.rs) and
  [golden vectors](../../test-cases/fixtures/crypto/README.md) define legacy decryption compatibility.
- [Host credential resolution](../../apps/cli/crates/client-host/src/host_credentials/super_source.rs),
  [env custody](../../apps/cli/crates/client-host/src/host_credentials/super_source/env_custody.rs),
  and [owner credentials](../../apps/runtime/spawn/src/owner_credential.rs)
  define host custody and admission.

The migration baseline is
`git show 4848d1b:openspec/specs/storage-and-vault/spec.md`.

Preview structured edits retain existing JSON column text when its typed value
is unchanged, including nested unknown fields, whitespace and omitted optionals.
Changed typed values serialize normally; application metadata validation still
rejects unsupported writes. The shared [record writer](../../apps/runtime/crates/storage/src/transport/local/structured_record.rs)
and [lifecycle regression](../../apps/runtime/crates/commands/src/runtime_executor/legacy_cli_tests/nested_metadata.rs)
cover title, parent, review, restore and import edits without a shadow payload.
Capture reuses these column values inside its writer transaction. Outbox sealing
validates the captured typed metadata and encrypts the exact immutable JSON once,
preserving nested omission/null distinctions in both existing namespaces.

### Preview optional binding draft

The [handoff receipt](../../apps/runtime/crates/storage/src/transport/local/store_scope.rs)
compares a verified installation, profile, database, owner, space and generation
with the selected store and its witness identity. Only the migration or fresh
creation owner may install it. Device history stays ineligible. An explicit
[bind](../../apps/runtime/crates/app/src/login_transaction/local_binding.rs)
pulls remote head IDs first. A collision holds publication for reconciliation.
One writer transaction captures current heads and sets the destination. Later
local writes append immutable operations even while signed out. The dispatcher
must supply its live selection under the identity fence at worker admission,
send and receipt application. Network waits happen outside that fence.
See [storage cases](../../apps/runtime/crates/storage/src/transport/local/store_scope_tests.rs)
and [loopback cases](../../apps/runtime/crates/app/src/login_transaction/local_binding_tests.rs).
The Preview HTTP sync draft resolves the active child through the existing
owner receipt and lease on every dispatch. A child trigger must name its exact
active ID; admission captures that child's outgoing boundary. Workers recheck
publication, worker generation, store generation and login epoch before send or
local application. Cloud expiry or logout cancels sync without revoking the
local REST scope, operation receipt or terminal SSE event. [Migrated-child cases](../../apps/runtime/crates/app/src/login_transaction/local_binding_device_tests.rs)
and [HTTP cases](../../apps/runtime/crates/commands/src/runtime_http/v1/operations/sync_child_tests.rs)
cover this draft. Readiness and selection-route qualification remain with
#400/#403. Independent prerequisite and integration gates remain open.
Fresh children retain their verified parent owner, including `local`, across
cloud login, logout and unreadable cloud sessions. Explicit HTTP binding still
requires the exact active child and verified destination account. Discovery,
durable endpoints, startup exclusion and Client2 expected-owner checks share
Runtime's verified library identity; native identity reads issue no grant.
Account-transaction expected-account checks remain cloud-account checks, with
the existing session revision, private parent, image and one-shot grant fences.
Native soft logout journals the cloud identity under the existing local owner
lock and identity fence, clears cloud credentials and retains local REST scope.
Resident legacy `sync` and automatic sync share the HTTP worker's selected-store
admission and phase dispatcher under the serving LocalBearer. Admission captures
the selected worker and outgoing boundary together; an active child never uses
the parent's queue boundary. Legacy sync releases the identity fence during
network waits and retries. Restore and resolve recheck the captured cloud epoch
inside their local commit phases. The [admission fixture](../../test-cases/fixtures/db/selected-sync-admission.mjs)
exercises automatic and legacy child uploads plus native logout during a delayed
legacy parent pull against an owned Runtime and synthetic loopback cloud.

The standalone [owned-child fixture](../../test-cases/fixtures/db/owned-child-bind.mjs)
creates a fresh library and alpha/beta entirely through HTTP. It checks explicit
alpha binding, encrypted head capture, unchanged device history, parent/beta
isolation, late replies after selection/logout, 401 expiry, readable operation
receipts/SSE and local data, stable identity and corrupt-session cold restart.
Client2's opt-in `TestRealRuntimeLocalLibraryIdentity` exercises the pinned native
identity read, Held completion, wrong expected-account/image rejection and
production stop/restart. These are local draft observations, not Preview
qualification or an integration approval. Combined-candidate and cross-platform
qualification must rerun after the prerequisite gate. CLI account/key maintenance
identity comparisons and live cloud interoperability are outside this receipt.

### Preview external SQL readers

On a converted library, open the SQLite URI with `mode=ro` and query
the active entries with the following stable column order.

~~~sql
SELECT id, title, content, kind, tags, project, importance, parent_id, created_at, updated_at
FROM memory_entries;
~~~

The view returns full bodies, raw kinds, comma-separated tags and the row's
version timestamp. Deleted rows and rows without a decoded body are excluded.
An empty string is a valid body. A live WAL reader needs access to SQLite's
shared memory and WAL files. Use a consistent backup for offline reads.
Runtime owns writes. First-party CLI and Client2 use HTTP or MCP.

HTTP archive export uses the same detached copy and Vault-lineage proof on
Windows, Linux and macOS. Native directory/file custody pins the selected source;
SQLite copying and sanitization run outside the owner identity fence, with
cancellation and scope checks between copy steps and before archive publication.

The Preview HTTP [archive restore](../../apps/runtime/crates/storage/src/transport/local/backup_restore.rs)
requires native confirmation and the exact existing owner, installation, space,
generation and binding receipt. It reuses the SQLite page installer, retains a
private online backup of all displaced work and grants, and installs the portable
copy without grants or its archive challenge table. Restored queues remain under
the existing snapshot sync quarantine until explicitly reviewed. Original migration
backups remain intact; local reads and subsequent startup require no Vault key.

## Runtime paths

Explicit sync snapshot reset uses the supplied Vault keys to seal deferred edits
inside the same immediate writer transaction as ancestry replacement and cursor
reset. It preserves the binding receipt and already sealed bytes, and never
contacts the server. Replacement operations stay beyond earlier captured upload
boundaries; concurrent captures resume after commit.
The command resolves the active parent or child through the existing local
selection receipt and lease while its writer owns the identity and execution
fences. Reset does not reacquire those fences. Before sealing a bound local queue,
the shared `BoundSync` check validates its selected scope, destination, cloud
session epoch and keys, including the selected store's snapshot quarantine.
An Alice-bound queue refuses reset under Bob's session without changing bytes.
Explicit reset invalidates both V1 and V2 cursors while retaining remote wire
evidence and current content; a restored lower V1 cursor can then be fetched.
It also retires V1 winner-refetch obligations against the old server snapshot.
Rejected versions remain exact local recovery evidence and never become uploads
or an assumed winner merely because reset was requested. Ordinary sync still
refuses a missing required winner until that explicit reset.
The admission fixture's `child-reset` and `parent-reset` cases verify deferred
sealing, sibling isolation and zero network requests through the owned binary.

The isolated Preview [inbound compatibility draft](../../apps/runtime/crates/storage/src/transport/local/sync/compatibility.rs)
preserves a complete structured original in the existing encrypted conflict inbox
before applying a rewrite with normalization or field-loss signatures. Both V1
receive and V2 deferred publication use the same transaction. Local recovery
namespaces are separate from server revisions and never enter the outgoing queue.
Sync counts and conflict inspection expose `incoming_compatibility_field_loss`.
`sync-history --local-conflicts --json` exports the exact authenticated decrypted
JSON text in `record.payload_json`, alongside its routing/deletion envelope.
This string is the authoritative recovery source; optional validated `entry`
display is independent. Unsupported typed fields do not prevent raw JSON export. Follow `summary.next_after`
with `--after` to inspect every retained local original. An unlocked selected
profile supplies export keys without a cloud binding. Local `sync-resolve`
`keep-current` with `--head-rev 0` settles only the local reference. Supported
`sync-restore` versions enter the ordinary content queue; acceptance settles the
local reference without a server resolution call. Outbound metadata validation
still refuses opaque edits. [Follow-up evidence](../../test-cases/fixtures/db/compatibility-407-recovery.md)
records the export recovery boundary and outstanding reviewer agreement. These
component results do not qualify #407; prerequisite and packaged-client gates remain open.

An authenticated request captures the live owner scope, then uses Runtime's
serving store. On startup, `startup_schema::open` checks supported schema versions,
opens an immediate transaction, validates existing tables, publishes a pre-DDL
backup where required, applies the schema work, runs `quick_check`, advances the
version, and commits. WAL setup follows the successful transaction.

Unlocking resolves the selected credential backend, validates the original
factor against the Vault, and hands private material over the host control path.
Transaction recovery uses its original receipt and exact custody slots; ordinary
session unlock does not consume a transaction slot as an implicit login.
See [CLI custody](cli-and-mcp.md#req-cli-005) and
[HTTP owner admission](runtime-http-and-lan.md).

## Failure/compatibility rules

<a id="req-store-001"></a>
### Requirement: [REQ-STORE-001] Runtime is the SQLite authority

Only Runtime opens or mutates SQLite. Core remains in-memory; CLI and Client2
must not open `.db` files or import server/storage implementations. Enforce the
boundary through [dependency checks](../../scripts/check-core-dependencies.mjs)
and [guardrails](../../scripts/check-guardrails.mjs), not by relying on caller
convention. Runtime-to-client types belong to [generated SDKs](contracts-and-sdks.md).

<a id="req-store-002"></a>
### Requirement: [REQ-STORE-002] Lossless, expand-only upgrades

Preserve authoritative columns, keys, ciphertext, nonces, and sync triggers in
`memories`, `memory_chunks`, `meta`, `sync_*`, `review_history`, `access_grants`,
`query_log`, `query_feedback`, `skill_runs`, `entry_audit`, `recall_pairs`, and
`core_artifacts`. Add columns with defaults or add tables; rebuild only derived
`retrieval_*` and `diary_*` caches.

Inspect the actual schema and triggers for legacy `user_version = 0`. Before DDL,
publish an atomic `<db>.bak-pre-v<N>-<ts>` through SQLite Online Backup. Migration
and `PRAGMA quick_check` share the transaction; failures roll back. Never advance
the marker backwards or open a higher unknown version for mutation
(`online_backup_keeps_wal_grants_and_pending_outbox_before_any_ddl`,
`owner_only_publication_precedes_schema_changes_and_collision_aborts`,
`refuses_an_unknown_version_before_any_local_database_mutation`).

Use the [database fixture guide](../../test-cases/fixtures/db/README.md) to verify
row preservation, pending outbox, recall, and idempotent restart. A schema-only
fixture does not prove complete production-data compatibility. The explicitly
gated `published_golden_repair_is_durable_and_failure_keeps_original` needs its
documented Golden input; an ignored test is not a passing migration receipt.

<a id="req-store-003"></a>
### Requirement: [REQ-STORE-003] Vault and profile continuity

Keep all four Vault unlock paths: legacy derivation with Account Secret (v1),
PBKDF2-SHA256 at 210k (v2), PBKDF2 with Secret Key (v3), and 18-byte `A3-...`
entropy with HKDF (v4). Preserve PBKDF2-SHA256 login hashing at 100k,
AES-256-GCM 12-byte nonces, unmarked ciphertext, and `rsrs:v1:` envelopes.

Preserve the domain strings `onememory:kek:v4`, `rsrs:kek:v4`,
`onememory:kek:v1`, `rsrs:kek:v1`, `rsrs:data:v1`, `rsrs:embedding:v1`,
`onememory:auth-salt:v1`, and `rsrs:auth-salt:v1`. The
[golden test](../../apps/runtime/crates/crypto/src/golden_tests.rs)
checks exact unwrap/decrypt results, both namespaces, authentication material,
and tamper rejection (`golden_vaults_domains_auth_and_ciphertexts`).

Retain `~/.rsrs/`, `RSRS_DATA_DIR`, `accounts/<name>/`, `session.json`,
`client.json`, diary caches, and `lock.db`. Keep keyring service `rsrs`, historical
`keyring_account` aliases, `--super`, and `rsrs keys-export`. Do not put plaintext
credentials in `session.json` or silently re-encrypt old data during login.

<a id="req-store-004"></a>
### Requirement: [REQ-STORE-004] Unverified state fails closed

Unreadable, malformed, or tampered config, state, and owner credentials are
unknown or rejected, never an empty trusted installation. Validate opened file
identity, ownership, type, and relevant permissions before use. Do not trust
symlinked or unverified credential directories. Runtime and CLI token persistence
also enforce [the local token boundary](runtime-http-and-lan.md#failurecompatibility-rules).

Use [Unix owner tests](../../apps/runtime/spawn/src/owner_credential/unix_tests.rs)
and [Windows owner tests](../../apps/runtime/spawn/src/owner_credential/windows_tests.rs)
for their native handle and filesystem rules. Config failure is distinct from
absence; it must not select a fresh profile or bypass account isolation.

<a id="req-store-005"></a>
### Requirement: [REQ-STORE-005] Linux headless credential custody

Linux alone supports `--no-keyring`, `RSRS_NO_KEYRING`, backend `env`,
`.env-custody`, and `RSRS_SUPER_FILE`. Default Linux selection tries
`secret_service`, then `kernel`, then `env`; explicit opt-out selects `env`.
Cache OS probing and emit at most one backend-selection warning per process.
Windows and macOS use `native` and reject headless env requests directly
(`env_custody_is_rejected_off_linux`). Historical migration and migrated-session
identity still require persistent native or Secret Service custody.

After rejecting off-Linux env mode, direct `RSRS_SUPER` wins. A healthy selected
OS entry wins over the file. File input is allowed for deliberate Linux env
sessions or true `NoEntry`/`BackendUnavailable`; preserve `AccessDenied`,
`PlatformFailure`, and structural errors without treating them as absence.
Historical Linux sessions without backend metadata retain their documented
Secret Service/kernel scan and inline Vault compatibility.

Open Linux secret files once with `O_NOFOLLOW | O_NONBLOCK`. Require a regular
file owned by the current user, no group/world permissions, at most 4096 bytes,
and bounded nonempty UTF-8. Never leak contents into errors. Runtime strips
secret-file environment aliases during startup.

Receipt-owned recovery files live under
`<control_root>/runtime/autostart/.env-custody/` with directory mode `0700`, file
mode `0600`, atomic synced writes, and exact validated slot keys. Recovery does
not substitute external env factors for missing slots. Active or unverifiable
journals protect all slots; only verified orphan slots and temporary files expire
after 60 seconds (`unverifiable_recovery_records_preserve_slots`,
`all_durable_record_owners_protect_every_factor_prefix`).

Before retirement, recheck journal ownership and opened slot identity. Unlink,
zero-overwrite, and sync the held handle; this is best-effort cleanup, not a claim
of erasure from snapshots or SSD history (`retirement_rechecks_journals_and_slot_identity`).
Lifecycle sweeps warn about skipped entries and continue; direct slot access
remains fail-closed. Preserve these distinct failure policies.

## Local verification

Run from the repository root; native custody and Golden tests need the platform
or fixtures described in their source and guides.

```powershell
node scripts/check-core-dependencies.mjs
node scripts/check-guardrails.mjs
node --test test-cases/fixtures/db/schema-fixture.test.mjs
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_crypto golden_vaults_domains_auth_and_ciphertexts
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_spawn owner_credential
cargo test --locked --manifest-path apps/cli/Cargo.toml -p respire_client_host env_custody
```

Native migration, decryption, and headless acceptance additionally use the
[compiled E2E guide](../../test-cases/README.md) and
[headless harness](../../scripts/e2e/headless-credentials.mjs). Do not count mock
or non-native results as those acceptance runs.
