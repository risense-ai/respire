# Lossless upgrade and recovery

Applies to M24 (#388, #391, #395, #397). Run rehearsals only on disposable profiles. The invariant is equality of all authoritative values and pending effects, with one additional local representation. A row count or a successful quick_check alone cannot establish it.

## Admission and version routing

At 410c3cc, schema_version::CURRENT is 1. startup_schema::open currently guards repair with old == 0. A version bump alone would reject a valid v1 library. Reserve the next free schema version N at implementation time (2 if still available). Preserve historical steps. Separate validation of an intact v1 shape from repair of a damaged one. Apply the same classification to detached archives before installation.

Evaluate in order before any open with create flags. Inspect existing files read-only first. A schema-less SQLite file at a pre-existing path is unidentified. Recheck identity and generation under the writer lock. Current N opens normally only when its shape is valid.

| Observation | Action | Required evidence |
| --- | --- | --- |
| Existing space expects a database but its file is missing, inaccessible, zero bytes, malformed or missing required tables | Stop, retain identity and offer recovery | No create, repair, rebind or mutation |
| Ambiguous identity, location, generation or prior use | Stop pending recovery | Never infer fresh intent from file absence or emptiness |
| Explicit fresh creation, verified unused destination and no expected prior library | Initialize only at an absent path under exclusive creation. Reclassify a collision | No Vault or network access |
| Existing valid empty library with a supported schema | Follow its actual version below, even with zero memories | Preserve meta, binding and pending operations |
| user_version 0 with user tables | Inspect columns, indexes, triggers and shipped variants. Apply supported legacy steps inside conversion | Published 1.x fixture plus populated copies |
| Valid version 1 | Explicit v1 to N transition | Real #359-created populated databases with WAL |
| Current version N | Validate and open normally | No conversion, backup, decrypt or queue duplication |
| Unsupported, partial, inconsistent or newer shape | Stop before mutation and report recovery state | Original file and profile remain recoverable |

## Independent oracle and resource gates

Before conversion #366 captures #359 behavior, authenticated raw payloads, source SQL and frozen fixture expectations. Read the converted copy with independent stock SQL. Compare typed values by stable key, including divergent envelope and payload fields. Share established crypto only. The expected and observed readers must not share the candidate mapper, defaults, normalization or serialization. Detect every one-at-a-time mutation in #366 and require a clean positive control. This is a test oracle. Runtime uses the original decoder and bounded, direct checks on the same stable source and destination inside its transaction. Do not ship a second business mapper or invoke an old binary on user data.

#361 records per-platform numeric budgets before candidate development. #395 uses empty, 1k and 100k-row copies, a large-body set of 100 distinct 1 MiB records, and a WAL-bearing populated copy. Exercise v0 and v1, all supported Vault/envelope combinations, multiple spaces, valid tombstones, missing capture and interrupted delivery. State which fixture covers each applicable combination. An unsupported combination needs #363 evidence. Measure wall time, peak RSS and peak additional disk including online backup, new pages, WAL or journal and temporary indexes. Test available space below the estimate and exhaustion after a successful preflight. Failure must preserve the original. Reject a breach of any frozen cap. Use a single SQLite transaction with bounded batches. Require reproduced failure of existing transactions and backup before considering extra recovery infrastructure.

## Device-space handoff

At #359 a parent and two device-only children can have three separate queues. The active selection, names and claim verification depend on Vault-backed state. Exercise a parent plus alpha and beta with distinct aliases, different owners or scopes, separate histories and at least one pending edit per child. Select beta before conversion. Verify each claim under its original installation, profile and owner before retaining keyless selection evidence. Preserve original claim material in private recovery custody. Do not persist plaintext factors.

Use one SQLite transaction per database. External receipts and selection do not share that transaction. Under existing ownership and journal controls retain the original scope set, stage validated keyless ownership and names, and publish the verified selection only after all referenced stores match their intended generations. Hold readers and workers for an incomplete handoff. On restart use durable evidence to finish the same selection or restore the matching private generation set. Ambiguity blocks admission without defaulting to the parent. Inject interruption before and after each database commit and before and after receipt and selection publication. Require exact IDs, aliases, original active beta and independent queue manifests after retry or rollback.

Preserve device-only pending evidence as local history with zero sendable operations while unbound. Never merge it into the parent queue. Binding alpha requires explicit ownership verification, initial pull and collision handling. Enqueue each eligible alpha head once, with a stable boundary for edits during binding. Replay binding after restart. No blind promotion of historical operations, duplicate head, parent or beta delivery. An already cloud-bound pending operation retains its original delivery identity.

## Preparation

1. Identify the installation, account, space, database and generation using existing ownership and recovery controls. Respect unfinished journals. Pause scoped writers, background indexing, uploads and pending apply work. Do not hold a database transaction while prompting.
2. Explain that all users and processes with file read access will see content, including portable backups. Show the destination and original backup location. Allow defer. Resolve and verify the original factors only for the bound legacy library. Cover Vault v1–v4, historical namespaces, marked and unmarked data. Never infer ownership from a plaintext owner string alone.
3. Acquire the existing migration lease and BEGIN IMMEDIATE. Recheck identity, version, schema and generation under lock. Restart preparation on mismatch. Estimate backup, WAL and conversion space from measured fixture expansion. On denial, insufficient space or ambiguous ownership, stop before DDL.
4. Use migration_backup::publish_before_ddl to publish a private, collision-safe SQLite Online Backup named `<db>.bak-pre-v<N>-<ts>`. Verify it on a separate connection, including committed WAL values, schema, integrity and source manifest. Keep it after success. A failed or incomplete publication forbids migration.

## Transaction

1. Compute an ordered source manifest from the same stable generation. Stream by primary key or composite identity. Use the original verified decoder as the independent source. Keep typed values in the comparison process only. Report per-table counts, mismatched identities in synthetic tests and a redacted verdict in production.
2. Apply additive DDL. Preserve legacy columns and original evidence. Inventory existing trigger SQL before changes. Replace affected capture, backfill, revision and witness triggers transactionally for the new format. Never run the old dirty backfill over newly converted rows. Suppress only conversion side effects inside this exclusive write operation. No persistent global bypass.
3. Decode rows in bounded batches within the same transaction. Read full content from authenticated payloads. Never reconstruct text from content_head. Preserve original unknown fields, string forms, timestamps, identities and relationships. Keep deleted rows with payloads and handle legitimate empty tombstones. Stop on malformed authoritative content or an unexplained projection mismatch.
4. Apply the single identity selected in #375. Preserve source order and identify the visible head by original evidence. Convert each pending version from its own snapshot. Preserve the exact sent or potentially sent envelope. Never regenerate its op_id or nonce. For a legacy dirty row without capture, follow verified pre-upgrade semantics once and record any justified backfill separately. The old outbox lacks a sent flag. Treat intact pending work as possibly sent irrespective of actual delivery. For bound work refetch and reconcile V1 or retry V2 idempotently. Only missing or unverifiable operation identity, required original bytes, content or ownership blocks this recovery. Never fabricate a head match.
5. Preserve remote-only undecodable evidence and reason in its existing recovery path. An unreadable authoritative local version blocks conversion. Materialize locally readable history for offline use. Preserve sync epochs, cursors, resolution intents and remote wire bytes. Maintain the old witness chain and its verification format. Establish a versioned continuation without synthetic edits.
6. Install and verify final capture, metadata, invalidation and witness behavior. Compare the target manifest with the source. Validate foreign keys, PRAGMA quick_check and expected trigger definitions. Reject unaccounted differences. Advance user_version in the same transaction, then commit once. Treat an ambiguous commit as unknown until reopen and classification.
7. Reopen before resuming workers. Check active scope, keyless reads, queue inventory and normal journal mode. Rebuild derived retrieval and diary caches only as required. A second cold open must be idempotent. Resume network work only on the verified binding with sync keys available.

## Comparison ledger

| Set | Compare | Allowed difference |
| --- | --- | --- |
| memories and diary source entries | All IDs, raw kinds, full payload fields, tombstones, outer values, dirty flags, legacy tuples, local counters | Approved structured fields and the identity mapping selected by #375 |
| memory_chunks, core_artifacts, embeddings, model selection | Ordered keys, bytes, profile and provenance | Explicitly derived retrieval and diary cache regeneration only |
| meta, sync_base, sync_outbox, inbox, heads and all sync_* tables | Exact operation order, bytes, status, base, ancestry, cursors, conflict and restore state | Required version references or snapshots, separately justified missing legacy capture |
| review_history, access_grants, query_log, query_feedback, skill_runs, entry_audit, recall_pairs | Full keyed rows and references | None |
| Witness and history | Original chain, available versions, recovery evidence | Documented version continuation |
| Profile files and other spaces | Preexisting layout, account and session binding, lock ownership, unaffected spaces | Verified backup and scoped handoff evidence preserving claims, aliases and active selection |

Enumerate sqlite_schema to catch additional tables. An unclassified authority blocks acceptance. Compare null, absent, empty, ordered arrays, binary values and nested extensions explicitly. Verify negative controls by mutating a copy of one value, dropping a pending operation and changing a parent reference.

## Recovery decision table

| Failure point | Recovery | Rehearsal |
| --- | --- | --- |
| Unlock, backup or validation | Leave original selected. Retry after fixing the cause | Wrong factors, access denied, corrupt row, disk full, backup collision |
| Before commit | Roll back DDL, data and triggers. Reopen the old generation before retry | Kill at each batch, trigger replacement and version write |
| Unknown commit or crash immediately after | Inspect version, manifests and matching scope receipts with workers paused. Proceed only with one complete generation | Kill before and after commit, restart twice |
| Post-commit defect | Pause new conversions and sync. Capture a verified online backup of the upgraded state and its pending work | Edit offline after upgrade and restore into a separate empty location |
| Downgrade requested | Use a separately verified original copy with a compatible binary. Keep upgraded files isolated from old writers, including ones without version guards | Verify original reader on original copy, refusal on guarded newer schema and path isolation for unguarded readers |

## Reconciliation after commit

| Observed delta since the original backup | Required outcome before a switch |
| --- | --- |
| None | Verify old reader on a separate copy and match the original manifest |
| Offline creation, edit or deletion | Verify the exact new ID, full value or tombstone on the reconciled copy, including relationships |
| Already acknowledged remote work | Compare server head and receipts. Avoid duplicate upload or resurrection on first sync |
| Pending, possibly sent or unresolved conflict | Preserve exact IDs, bytes, ancestry and both versions. Verify retry or resolution in isolation |
| Unsupported field, unrecoverable delivery identity, missing history or failed comparison | Hold the switch. Keep both verified generations and pause sync |

Test mixed deltas as well as each row independently. Prefer existing import, export and recovery tools. A general reverse converter requires a demonstrated gap and separate review. A safe hold for an unsupported downgrade is a required outcome. Loss of an authoritative value in forward migration always fails.

Private rollback snapshots retain access_grants and matching ownership receipts. Portable copies follow the existing detached backup policy and remove access_grants without changing the live database. Verify both policies on copies. For device-space rollback switch only a complete, verified database and claim set with the original aliases and active child.

Never overwrite a newer library with its pre-conversion backup. Compare the current manifest with the original and account for every subsequent edit, deletion, pending operation and receipt. Reconcile on a separate copy with a supported recovery tool before switching active paths. If reconciliation is incomplete, preserve both generations, keep sync paused and hold rollback. Do not infer cloud recovery from a successful local restore.
