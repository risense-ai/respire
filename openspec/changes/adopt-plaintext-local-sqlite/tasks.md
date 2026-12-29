# Delivery plan

**Preview implementation authorized.** [Project 5](https://github.com/orgs/risense-ai/projects/5) tracks 52 tasks. Integrate reviewed work only into `Preview`. [Acceptance](acceptance.md) governs closure. Production rollout and merges to main or Develop are outside this authorization.

Requires lists direct prerequisites. All must pass independently. Issue numbers are identifiers. Siblings may proceed independently when their inputs are ready. A phase ends with a separate review of every task in its dependency closure. #376 precedes #375 because the identity decision governs capture. Use one coordinated integration change for coupled contract and client updates.

Deliver implementation through small PRs targeting `Preview`, each with one coherent responsibility, an explicit dependency closure, targeted execution and independent audit. Remove superseded logic in the same PR as its replacement. Each submitted head requires bot review and passing integration checks before merge.

Draft [#414](https://github.com/risense-ai/respire/pull/414) retains the full candidate and historical evidence. The assembled `Preview` branch receives final phase qualification after the individual PRs land. Preparatory PR integration leaves task prerequisites and formal acceptance gates in force.

## 1. [M20 · Baseline and compatibility contract](https://github.com/risense-ai/respire/milestone/20)

Freeze authority, fixtures, compatibility and budgets at #359. Gate #366 — All 11 requirements mapped, every source and endpoint classified, old builds pinned, corruption controls detected and numeric budgets frozen.

- [x] 1.1 [M20.01 · #361](https://github.com/risense-ai/respire/issues/361) Freeze the architecture and review rules
  - Requires — None beyond separate implementation authorization
  - Scope — AGENTS.md and docs/subsystems/storage-and-vault.md
  - Goal — Lock the four local-first decisions and distinguish plan review, implementation authorization and release.
  - Acceptance — Trace all 11 OpenSpec requirements to an owner path, an observable check and a phase verdict. All 52 tasks remain open after a plan pass.
  - Independent audit — Compare AGENTS and subsystem boundaries. Reject premature activation, external SQL writes or any claim of product qualification from a document check.
- [x] 1.2 [M20.02 · #362](https://github.com/risense-ai/respire/issues/362) Inventory every stored field and wire path
  - Requires — None beyond separate implementation authorization
  - Scope — protocol, storage, app and commands
  - Goal — Produce one authority and lifecycle map for every SQLite field, stored payload and network path at #359.
  - Acceptance — Diff the v0 and v1 catalogs, triggers and PayloadV2 against the map. Account for every field, including nulls, extensions, derived data, local logs and each V1/V2 serializer. Zero unclassified inputs.
  - Independent audit — For each proposed column show why reuse or derivation fails. Flag a second editable copy, a local projection on the wire or a missing retention owner.
- [ ] 1.3 [M20.03 · #363](https://github.com/risense-ai/respire/issues/363) Pin legacy readers and encrypted vectors
  - Requires — None beyond separate implementation authorization
  - Scope — test-cases/fixtures/db and crypto
  - Goal — Pin the historical client and server compatibility matrix before changing formats.
  - Acceptance — Record hashes, OS, supported release families, oldest V1, V2, #359, unchanged server build/configuration and existing capabilities. Decode Vault v1–v4 and marked/unmarked fixtures. Record old-only edit, reparent, rejection and pending-history behavior.
  - Independent audit — Cross-check the support roster with shipped artifacts. Separate real binary receipts from fixtures. Block a missing required build or a narrowed support claim.
- [ ] 1.4 [M20.04 · #364](https://github.com/risense-ai/respire/issues/364) Build a semantic comparison oracle
  - Requires — #362, #363
  - Scope — test-cases/fixtures/db
  - Goal — Establish independent expected values for the entire upgrade.
  - Acceptance — On synthetic copies compare frozen #359 reads plus raw decrypted payloads and source SQL to independent target SQL. A clean control matches. Independently corrupt a tail, raw kind, null, link, nested key, operation order and pending row. Every mutation must fail.
  - Independent audit — Trace both readers. Reject a shared migration mapper, shared normalization or count-only checks. Reuse verified crypto and keep this oracle test-only.
- [x] 1.5 [M20.05 · #365](https://github.com/risense-ai/respire/issues/365) Measure the merged write and status paths
  - Requires — None beyond separate implementation authorization
  - Scope — scoped_metadata.rs, light_snapshot.rs and Client2 telemetry
  - Goal — Freeze repeatable #359 performance and resource limits before implementation.
  - Acceptance — At 1k and 100k rows collect five runs of 100 writes each, p50/p95, row visits, warm status probes and redacted 503 output. Publish numeric caps with units, host, large-body fixture, queue, migration time, peak RSS and disk allowance per supported platform. Freeze separate oversized and sendable queue fixtures, plus expected telemetry on instance switch, duplicate event and opt-out.
  - Independent audit — Recompute caps from raw runs and documented capacity assumptions. Reject post-candidate tuning, a warm poll probe, a scoped full scan or a missing resource cap.
- [ ] 1.6 [M20.06 · #366](https://github.com/risense-ai/respire/issues/366) Audit the baseline and approve the change boundary
  - Requires — #361, #364, #365
  - Scope — OpenSpec and subsystem references
  - Goal — Independently sign off the baseline and decision boundaries.
  - Acceptance — Replay a clean and a corrupted fixture, trace one edit and each upload shape, recompute a timing cap and verify the M20 evidence inventory. Hold for any missing support cell or unexplained field.
  - Independent audit — Check that measured behavior justifies each proposed exception. Reject new cloud requirements and speculative storage or compatibility layers.

## 2. [M21 · Structured local SQLite](https://github.com/risense-ai/respire/milestone/21)

Prove a single structured local authority without cloud credentials. Gate #374 — Keyless CRUD, soft restore, purge, expiry, recall and SQL parity pass without a shadow copy or scoped full scan.

- [ ] 2.1 [M21.01 · #367](https://github.com/risense-ai/respire/issues/367) Separate local records from network types
  - Requires — #366
  - Scope — crates/protocol and crates/crypto
  - Goal — Keep plaintext local records out of transport APIs while preserving the existing encrypted input shape.
  - Acceptance — Build dependent consumers. A negative compile case rejects a local record at the transport boundary. Existing marked and unmarked encrypted fixtures retain their wire fields.
  - Independent audit — Review every conversion into the network type. Reject a generic serializer escape, an unused wrapper or a second cipher implementation.
- [ ] 2.2 [M21.02 · #368](https://github.com/risense-ai/respire/issues/368) Define the additive structured schema
  - Requires — #366
  - Scope — storage/transport/local/schema.rs
  - Goal — Specify and exercise the smallest additive structured schema in isolated databases.
  - Acceptance — Map proposed columns back to #362. Reopen fresh storage twice with identical schema, defaults and indexes. Exercise absent, null and empty values. Preserve original evidence. Defer sync identity changes to #376.
  - Independent audit — Reject an independently editable JSON mirror, duplicated metadata columns, a premature counter or a destructive table rebuild.
- [ ] 2.3 [M21.03 · #369](https://github.com/risense-ai/respire/issues/369) Round-trip all business fields
  - Requires — #367, #368
  - Scope — storage/transport/local.rs and protocol
  - Goal — Round-trip all typed business data including unknown extensions.
  - Acceptance — Run #364 over create, edit and reparent with divergent outer and inner times and owners, ordered links, unknown kinds, f32 emotion, Unicode and content beyond 500 characters. Zero unexplained differences.
  - Independent audit — Inspect raw SQL against the original payload. Reject truncation, type coercion or repeated parse and serialization in a local read.
- [ ] 2.4 [M21.04 · #370](https://github.com/risense-ai/respire/issues/370) Publish the read-only memory_entries view
  - Requires — #368
  - Scope — storage schema and docs/subsystems/storage-and-vault.md
  - Goal — Define the stable active-only memory_entries view for external readers.
  - Acceptance — With stock SQLite mode=ro read the ten documented columns, full text and Unicode on a committed WAL snapshot. Reopen after deletion and observe zero deleted rows.
  - Independent audit — Inspect view SQL for credential exposure, duplicate stored content and Runtime-only functions. CLI and Client2 keep their API boundary.
- [ ] 2.5 [M21.05 · #371](https://github.com/risense-ai/respire/issues/371) Move local operations to structured records
  - Requires — #369, #372
  - Scope — app memory, review and diary paths
  - Goal — Use one structured local path for memory, review, diary, soft deletion and permanent purge.
  - Acceptance — Without keys run CRUD, reparent, review and diary restart on fresh and converted-shape fixtures. Restore a soft delete. Purge twice and expect success both times, restore 404, no body or derived hits. Repeat cleanup for due tombstones and retain non-due controls. Zero Vault calls.
  - Independent audit — Inspect manual, remote-empty and expiry paths for one clearing rule independent of ciphertext presence. Check structured values, legacy evidence, vectors and caches. Reject a fallback that restores purged content.
- [ ] 2.6 [M21.06 · #372](https://github.com/risense-ai/respire/issues/372) Update invalidation and witness inputs
  - Requires — #368
  - Scope — revision_schema.sql, witness_schema.sql and retrieval
  - Goal — Preserve witness continuity and invalidate only content-dependent data.
  - Acceptance — Change only a long body tail. Observe one source invalidation and a verifiable chain prefix. A recall counter change or receipt produces zero content invalidations. Verify witness distinguishes soft delete from purge even with empty legacy columns. A repeated purge emits no second content change.
  - Independent audit — Check trigger coverage against #362. Avoid a second global revision mechanism, full-history hashing per write or replaying migration as user activity.
- [ ] 2.7 [M21.07 · #373](https://github.com/risense-ai/respire/issues/373) Refresh resident recall without decrypting
  - Requires — #371
  - Scope — app/resident.rs, diary and Core adapters
  - Goal — Refresh resident recall and diary indexes from local records without Vault.
  - Acceptance — With the same model and fixtures compare expected recall IDs before and after restart. Edit a tail, remove an entry and verify fresh results and no scoped full scan.
  - Independent audit — Inspect Core boundaries, row visits and lock duration. Reject full reloads on a single edit, redundant body copies and new polling loops.
- [ ] 2.8 [M21.08 · #374](https://github.com/risense-ai/respire/issues/374) Audit the local store in isolation
  - Requires — #370, #373
  - Scope — Runtime storage, app and DB fixtures
  - Goal — Certify keyless local storage in isolation before sync integration.
  - Acceptance — Independently replay SQL, CRUD, recall and witness checks including soft restore, manual purge, expiry and remote-empty application on both schema fixtures. Require exact expected rows, no recoverable purged body in live reads, zero Vault calls and scoped plans within #365 limits.
  - Independent audit — Trace one write and one cold reopen. Reject a second authority, an always-on legacy fallback or an enabled production conversion path.

## 3. [M22 · Durable local edits and receipts](https://github.com/risense-ai/respire/milestone/22)

Choose minimum edit identity and preserve durable pending effects. Gate #380 — Ordinary retries preserve identity. Authorized protocol transitions rebuild ancestry safely. Oversized retention and sendable cleanup meet separate budgets.

- [ ] 3.1 [M22.01 · #375](https://github.com/risense-ai/respire/issues/375) Capture immutable pending snapshots
  - Requires — #376
  - Scope — sync_schema.sql and local write transaction
  - Goal — Capture each required bound edit and its immutable version atomically.
  - Acceptance — Commit A, B and delete C offline. Verify exact version order, parents and bases. Abort D and observe neither effect. Repeat 100 edits of a 1 MiB body while unbound and observe zero cloud operations.
  - Independent audit — Check one capture mechanism per mutation. Compare retained snapshots to #363 history obligations. Avoid an additional full copy when an immutable source already exists.
- [ ] 3.2 [M22.02 · #376](https://github.com/risense-ai/respire/issues/376) Separate local revisions from cloud cursors
  - Requires — #374
  - Scope — local/sync.rs and revision.rs
  - Goal — Choose the minimum durable edit identity before changing capture or receipts.
  - Acceptance — Compare scoped op_id and existing sequence or head mapping against a new local counter. Replay equal timestamps, restart, delete/recreate, late A after B and unbound edits. Record the chosen identity and exact winning head in every case. Distinguish ordinary retries from first V2 negotiation with a legacy parent and explicit snapshot reset.
  - Independent audit — Prefer existing identity if it passes. Permit a counter only with a reproduced gap and one authoritative mapping. Keep cache revision and server cursor independent.
- [ ] 3.3 [M22.03 · #377](https://github.com/risense-ai/respire/issues/377) Match receipts to the submitted revision
  - Requires — #375
  - Scope — local/sync.rs acknowledge
  - Goal — Retire only the submitted operation and protect newer edits.
  - Acceptance — Accept matching A, delay or duplicate A after B, delete during A, restart before ack and inject mismatched IDs or counts. Only matched terminal operations retire. Newer work stays pending. Invalid batches change zero rows.
  - Independent audit — Check indexed receipt matching, dirty state and conflict retention. Reject body comparisons, a second revision tracker or a compensating worker.
- [ ] 3.4 [M22.04 · #378](https://github.com/risense-ai/respire/issues/378) Preserve queue ancestry through recovery
  - Requires — #375
  - Scope — local/sync.rs and sync/history.rs
  - Goal — Recover order and ancestry without duplication or unbounded retention.
  - Acceptance — Restart mid-send and split pages. Check per-object order and parent mapping after V1 legacy parent to V2 and explicit reset. Retired IDs cannot confirm replacements. Measure 100 bound 1 MiB edits offline. Separately use 100 sendable 64 KiB edits for receipt and cleanup accounting against #365.
  - Independent audit — Trace replacement lineage and finite batch boundaries. Preserve history and every referenced snapshot. No extra queue, compactor or retry daemon. Never count an oversized item as acknowledged.
- [ ] 3.5 [M22.05 · #379](https://github.com/risense-ai/respire/issues/379) Rework conflict identity and retention
  - Requires — #375
  - Scope — local/conflicts.rs, sync/history.rs and sync_remote_heads
  - Goal — Preserve recoverable conflicts, remote evidence and history when matching versions.
  - Acceptance — Exercise equal bodies with distinct operations, remote deletion, unresolved conflicts and restore intents. Cleanup preserves every referenced version. Releasing the final reference permits cleanup under the frozen retention policy. After purge retain only required sync and recovery evidence. Ordinary reads and restore cannot rehydrate the body. A local purge and a received empty tombstone must not echo each other.
  - Independent audit — Trace cleanup predicates back to operation identity and historical guarantees. Reject ciphertext equality as local identity and duplicate history stores.
- [ ] 3.6 [M22.06 · #380](https://github.com/risense-ai/respire/issues/380) Audit transactional queue behavior
  - Requires — #377, #378, #379
  - Scope — storage sync tests and app sync tests
  - Goal — Audit queue atomicity, identity and retention independently.
  - Acceptance — Replay delayed ack during an edit, rollback and restart, then reconcile every operation, parent, dirty bit, retained byte budget and unresolved version. Zero missing or extra effects.
  - Independent audit — Inspect all capture and cleanup sites. Require one owner per state transition and a failing counterexample for any added identity or retry machinery.

## 4. [M23 · Client-side encrypted sync](https://github.com/risense-ai/respire/milestone/23)

Seal business data on the device and preserve deployed V1 and V2. Gate #387 — Each serializer matches #359, V1 rollback and refetch and V2 atomic evidence and replay pass. No plaintext egress or required server changes.

- [ ] 4.1 [M23.01 · #381](https://github.com/risense-ai/respire/issues/381) Seal outbound operations once on device
  - Requires — #380
  - Scope — app/sync.rs and crypto/engine.rs
  - Goal — Seal each outbound version once for its exact account, space and operation.
  - Acceptance — Race two workers, lose a reply and restart. Only the durably selected envelope is sent and retried byte-for-byte. A locked key, sealing failure or changed scope before send yields zero business requests.
  - Independent audit — Trace the existing Vault domains, nonce lifecycle and worker ownership. Reuse existing serialization and lock boundaries. No database lock spans network I/O.
- [ ] 4.2 [M23.02 · #382](https://github.com/risense-ai/respire/issues/382) Constrain every upload adapter
  - Requires — #381
  - Scope — app/transport/remote.rs
  - Goal — Preserve the three deployed upload shapes with a shared sealed input.
  - Acceptance — Compare captures to #363. V1 single and batch omit user and force empty embedding_enc, including 404 fallback. V2 keeps user in the blob and its operation fields. Check encrypted byte limits, oversized retention, tombstones and no V2 downgrade. For a 1 MiB body require a visible size error, no send and preserved work. In a separate queue confirm 64 KiB bodies fit after sealing and framing. Keep the deployed limit.
  - Independent audit — Review exact key sets and endpoint wrappers including error branches. Reject a universal wire DTO, a local field leak or any server requirement.
- [ ] 4.3 [M23.03 · #383](https://github.com/risense-ai/respire/issues/383) Apply V2 pages with authenticated decode
  - Requires — #380
  - Scope — storage/local/sync.rs and app/sync.rs
  - Goal — Apply V2 pages atomically with durable recovery for undecodable records.
  - Acceptance — Replay valid, duplicate and corrupt changes, then abort before commit. A committed page retains exact raw evidence, reason and cursor together. Invalid content never replaces visible data. A failed page advances nothing. Valid replay creates no echo.
  - Independent audit — Trace inbox, remote head, visible head, pending edits and diary protection separately. Reuse one page transaction and the existing recovery path.
- [ ] 4.4 [M23.04 · #384](https://github.com/risense-ai/respire/issues/384) Preserve V1 pull and acknowledgement semantics
  - Requires — #382
  - Scope — app/sync.rs legacy path and local apply_legacy
  - Goal — Keep V1 fetch, LWW, rejected writes and refetch convergence compatible.
  - Acceptance — Corrupt a middle item and require full rollback with unchanged cursor. Replay accepted, rejected and lost-reply pushes. Refetch the winner, retain rejected evidence and protect newer edits. Restart after interrupted refetch and compare final state with #363. Negotiate V2 with an acknowledged V1 parent and pending child. Rebuild once and compare new ancestry with archived lineage.
  - Independent audit — Inspect V1 booleans and response length. Reject synthetic server op IDs, V2 quarantine semantics on V1, false success or an endless retry of a terminal rejection.
- [ ] 4.5 [M23.05 · #385](https://github.com/risense-ai/respire/issues/385) Port conflict restore and history replay
  - Requires — #382, #383
  - Scope — app sync resolution and storage history
  - Goal — Restore encrypted history through the same scoped outbound path.
  - Acceptance — Exercise both conflict choices, lose a resolution reply and retry. Match the original intent, one effective restore and correct head. Undecodable history remains recoverable.
  - Independent audit — Review restore identity and pending-work protection. Reject a parallel restore uploader, a second seal path or deletion of unresolved evidence.
- [ ] 4.6 [M23.06 · #386](https://github.com/risense-ai/respire/issues/386) Prove ciphertext-only egress
  - Requires — #384, #385
  - Scope — remote adapters, diagnostics and test server
  - Goal — Prove all client egress paths carry only permitted controls and sealed business content.
  - Acceptance — Inject distinct synthetic markers in all business fields. Capture requests after decoding transport wrappers, retries, history, fallback and client diagnostics. Verify an encrypted positive round trip and a deliberately exposed marker failing each scanner. Zero real fixture leaks.
  - Independent audit — Cross-check every adapter in #362 including errors. Inspect allowlists as well as marker scans. Reject logging plaintext, secrets or redundant production scanners.
- [ ] 4.7 [M23.07 · #387](https://github.com/risense-ai/respire/issues/387) Audit the frozen cloud contract
  - Requires — #386
  - Scope — protocol fixtures and unchanged server build
  - Goal — Verify the frozen contract against the pinned server before migration.
  - Acceptance — Independently replay each V1 and V2 route with test profiles and compare to #363. Require identical protocol shapes, rejection behavior, recoverable retries and no required server change or blanket reupload.
  - Independent audit — Inspect both negative and positive controls. Isolate candidate transport tests from later packaged-client qualification. Reject a new cloud capability dependency.

## 5. [M24 · Lossless legacy upgrade and recovery](https://github.com/risense-ai/respire/milestone/24)

Verify legacy conversion, interruption and post-upgrade recovery. Gate #397 — Every space, claim and pending effect reconciles. Unknown delivery with intact evidence remains recoverable. Resource limits pass. Incomplete rollback preserves both generations and blocks switching.

- [ ] 5.1 [M24.01 · #388](https://github.com/risense-ai/respire/issues/388) Classify existing libraries before writes
  - Requires — #387
  - Scope — startup_schema.rs and schema_version.rs
  - Goal — Classify source identity and schema before any create, repair or conversion.
  - Acceptance — Test explicit fresh creation, missing expected file, zero bytes, unreadable, ambiguous, inspected v0, valid v1, current, damaged and future schemas. Only verified fresh intent may initialize an absent path. All blocked cases leave source and profile intact.
  - Independent audit — Check read-before-create ordering in live and detached paths. Keep v1 transition separate from repair. Reject a second schema detector or a default empty fallback.
- [ ] 5.2 [M24.02 · #389](https://github.com/risense-ai/respire/issues/389) Verify legacy authority and unlock once
  - Requires — #388
  - Scope — app/migration_material.rs and login_transaction
  - Goal — Verify original owner, space and factors before converting legacy content.
  - Acceptance — For authorized Vault v1–v4, marked and unmarked copies, verify one unlock per conversion. Wrong account, missing or denied factors, ambiguous ownership and defer leave the original selected and queue unchanged. With parent and two legacy device spaces verify each claim, alias, active selection and distinct queue. A missing child claim cannot select the parent.
  - Independent audit — Trace existing credential and journal paths through the Vault-dependent device-space state. Preserve ownership before switching to keyless selection. Reject fallback to a parent, repeated prompts or stored plaintext factors.
- [ ] 5.3 [M24.03 · #390](https://github.com/risense-ai/respire/issues/390) Publish an atomic rollback backup
  - Requires — #388
  - Scope — storage/local/migration_backup.rs
  - Goal — Prove a private, verified pre-DDL backup of the stable generation.
  - Acceptance — Under existing writer exclusion publish an online backup including committed WAL data. Reopen it separately and match the original manifest. Collision, low space, failed publication or changed generation must stop before DDL.
  - Independent audit — Check the backup and migration see the same source. Reuse the native backup primitive. Reject ad hoc file copies or a parallel recovery journal.
- [ ] 5.4 [M24.04 · #391](https://github.com/risense-ai/respire/issues/391) Convert full records transactionally
  - Requires — #389, #390
  - Scope — storage schema and app migration
  - Goal — Convert all authoritative memory and diary values in one bounded transaction.
  - Acceptance — Compare v0 and v1 rows to #364 including valid empty tombstones, deleted bodies, unknown kinds and extension data. Corrupt a middle row and require full rollback. Zero fabricated edits, duplicate authority or unexplained field deltas.
  - Independent audit — Check memory and space accounting, legacy tuple preservation and trigger scope. Reject content_head reconstruction, per-batch commits and a persistent bypass switch.
- [ ] 5.5 [M24.05 · #392](https://github.com/risense-ai/respire/issues/392) Carry pending operations across the cutover
  - Requires — #389, #390
  - Scope — sync_schema.sql, outbox and recovery intents
  - Goal — Carry every pending effect and possibly delivered envelope across upgrade.
  - Acceptance — For both never-sent and lost-reply pending records retain exact identity, sealed bytes, sequence, base, ancestry and dirty status. Replay V2 idempotently or refetch V1. Preserve each device-only child queue with zero sendable work. Backfill only proven missing legacy captures once.
  - Independent audit — Unknown delivery alone is safe with verified ownership, content, identity and original envelope. Block unrecoverable evidence or scope. Reject nonce regeneration, copying the current head or treating a child queue as the parent queue.
- [ ] 5.6 [M24.06 · #393](https://github.com/risense-ai/respire/issues/393) Preserve history and non-memory authority
  - Requires — #389, #390
  - Scope — sync inbox, witness, review and diagnostic tables
  - Goal — Retain non-memory authority, readable history and raw recovery evidence.
  - Acceptance — Compare keyed manifests for all #362 sets including logs, grants, chunks, artifacts, sync evidence, resolutions and witness prefix. Decode available history offline. Preserve opaque remote failures and stop on unreadable local authority.
  - Independent audit — Check every allowed difference against the ledger. Rebuild only derived retrieval and diary caches. Reject a shadow history table where existing records suffice.
- [ ] 5.7 [M24.07 · #394](https://github.com/risense-ai/respire/issues/394) Commit only verified upgrades
  - Requires — #391, #392, #393
  - Scope — startup_schema.rs and transaction finalization
  - Goal — Publish exactly one verified database generation.
  - Acceptance — Inject a valid SQLite page with a semantic mismatch and require rollback. On success verify foreign keys, quick_check, trigger set and parity before version advancement. Reopen twice with zero duplicate backups, edits or queue changes.
  - Independent audit — Trace one shared transaction through all three conversions. Check the independent #364 comparison separately from runtime verification. Reject count-only success or extra commit markers.
- [ ] 5.8 [M24.08 · #395](https://github.com/risense-ai/respire/issues/395) Exercise crash and disk failure recovery
  - Requires — #394
  - Scope — test-cases/fixtures/db and compiled Runtime
  - Goal — Demonstrate recovery and bounded resource use under interruption.
  - Acceptance — Run the migration size matrix and inject disk exhaustion, contention and process termination before DDL, mid-batch, at trigger install, version write and both sides of commit. Two reopens yield one complete generation and a verified original. Meet #365 limits. Kill on both sides of each database commit and active-space receipt publication. No mixed selection, fallback to parent or cross-space send.
  - Independent audit — Inspect actual peak bytes, RSS and elapsed time. Use SQLite recovery first. Reject any new recovery layer without a demonstrated failure of existing guarantees.
- [ ] 5.9 [M24.09 · #396](https://github.com/risense-ai/respire/issues/396) Handle detached restores and downgrade
  - Requires — #394
  - Scope — app/snapshot, migration/snapshot and startup validation
  - Goal — Protect all post-upgrade work during restore or downgrade.
  - Acceptance — Restore a legacy archive and a new backup separately. Reconcile creates, edits, deletes, acknowledged work, pending work and conflicts on copies. Unsupported fields or incomplete recovery retain both generations and block switching. Verify old-writer path isolation. Rehearse rollback of both device databases with matching claims, aliases and original active selection.
  - Independent audit — Audit pending receipts and active path before and after recovery. Prefer existing import and export. Reject destructive overwrite or a general reverse migrator without a demonstrated gap.
- [ ] 5.10 [M24.10 · #397](https://github.com/risense-ai/respire/issues/397) Audit the full migration matrix
  - Requires — #395, #396
  - Scope — native upgrade harness and recovery report
  - Goal — Independently certify migration parity, retry and safe downgrade.
  - Acceptance — Reproduce the M24 matrix across supported OS, source shapes, Vault variants, WAL and multiple spaces. Replay at least one failure per transaction boundary. Require zero unexplained differences, lost effects or forced reuploads. On actual converted copies verify restore after soft deletion, purge twice, restore 404, age-based clearing and remote empty tombstone with correct witness and queue behavior.
  - Independent audit — Compare raw manifests, crash transcripts and recovery evidence independently. Reject a shared oracle, a waived resource breach or a switch with unrepresented new data.

## 6. [M25 · Keyless startup and agent access](https://github.com/risense-ai/respire/milestone/25)

Qualify independent local startup, optional binding and portable access. Gate #405 — Every supported entry works offline. Ownership, stale workers, UI, backup and admission cases pass without parallel state machines.

- [ ] 6.1 [M25.01 · #398](https://github.com/risense-ai/respire/issues/398) Separate local readiness from cloud unlock
  - Requires — #397
  - Scope — runtime startup and app session state
  - Goal — Make fresh and converted local readiness independent of cloud keys.
  - Acceptance — Cold-start offline with an empty or denied keyring. CRUD, recall and restart succeed with zero local Vault lookups. Locked legacy profiles remain identifiable and never open as empty.
  - Independent audit — Trace real startup and background workers. Use the current store lifecycle. Reject another readiness cache, hidden keyring probes or weakened local admission.
- [ ] 6.2 [M25.02 · #399](https://github.com/risense-ai/respire/issues/399) Bind optional accounts to local spaces
  - Requires — #398
  - Scope — app/auth and login_transaction
  - Goal — Bind a local space explicitly and isolate queues and workers across account changes.
  - Acceptance — On two migrated device spaces keep legacy pending history ineligible while unbound. Bind only alpha twice with restart and a concurrent edit. Pull first and enqueue each eligible alpha version once. Beta and parent remain isolated. Logout, expiry and A to B mid-upload cannot retarget work, apply stale receipts or delete data.
  - Independent audit — Check durable owner, selection, generation and recovery before admitting a worker. Use existing scope publication and journal logic. Reject a parallel account state machine or automatic replay of legacy device-only pending work.
- [ ] 6.3 [M25.03 · #400](https://github.com/risense-ai/respire/issues/400) Expose readiness through supported contracts
  - Requires — #399
  - Scope — contracts/runtime-api, Runtime HTTP and generated SDKs
  - Goal — Express local, migration and sync readiness via capabilities and generated SDKs.
  - Acceptance — Validate OpenAPI and route parity. Exercise old/new host and Runtime combinations, unauthenticated LAN denial, owner isolation and keyless local use. Regenerated clients agree with the contract.
  - Independent audit — Inspect capability selection and sibling clients. Reject version comparisons, handwritten DTOs and redundant status endpoints. Land affected consumers together.
- [ ] 6.4 [M25.04 · #401](https://github.com/risense-ai/respire/issues/401) Enable CLI and MCP offline startup
  - Requires — #400
  - Scope — apps/cli and host supervision
  - Goal — Enable offline CLI and MCP use while keeping legacy command behavior.
  - Acceptance — Start actual CLI and MCP stdio with empty credentials. Create, read and recall, fail an explicit sync and read again. Compare JSON envelopes, flags and exit outcomes with #359.
  - Independent audit — Check host supervision and credential discovery. Reject direct SQL, command-specific unlock patches and repeated Runtime startup.
- [ ] 6.5 [M25.05 · #402](https://github.com/risense-ai/respire/issues/402) Present first run and migration in Client2
  - Requires — #400
  - Scope — apps/client2 and localized resources
  - Goal — Offer immediate local use and informed legacy migration in Client2.
  - Acceptance — Exercise fresh start, disclosure of plaintext access and backup location, defer, wrong key, retry and resume in registered Playwright tests. Attach en and zh screenshots. Cancellation preserves the old library.
  - Independent audit — Trace UI state to Runtime capabilities. Reject duplicated migration decisions, hidden automatic conversion or extra confirmation for normal local reads.
- [ ] 6.6 [M25.06 · #403](https://github.com/risense-ai/respire/issues/403) Separate sync settings from local deletion
  - Requires — #400
  - Scope — apps/client2 account and sync controls
  - Goal — Distinguish sign-out, locked sync and local removal in Client2.
  - Acceptance — Run registered en and zh Playwright flows for pending edits, unlock, expiry, sign-out, restart and account switch. Verify accurate scoped counts, retained local data and bilingual screenshots.
  - Independent audit — Confirm deletion requires its own explicit action. Reuse published status and #359 light snapshots. Reject duplicate polling, key checks or GUI-owned binding logic.
- [ ] 6.7 [M25.07 · #404](https://github.com/risense-ai/respire/issues/404) Support portable backups and agent reads
  - Requires — #399
  - Scope — Runtime backup, import/export and CLI documentation
  - Goal — Provide a consistent portable SQLite backup and stable external read instructions.
  - Acceptance — Back up committed WAL content, restore to a separate offline profile and read full rows using stock SQLite. Round-trip existing import. Verify no automatic binding, upload or credential exposure and preserve original recovery evidence. Portable copies strip access_grants. Private rollback copies retain exact grants. The source stays intact.
  - Independent audit — Audit detached owner and queue handling. Reuse SQLite Online Backup and existing importers. Reject a new archive format, a second write API or automatic replay on another account.
- [ ] 6.8 [M25.08 · #405](https://github.com/risense-ai/respire/issues/405) Audit user entry points and authorization
  - Requires — #401, #402, #403, #404
  - Scope — CLI, Client2, MCP and Runtime binary E2E
  - Goal — Independently verify all user entry points and owner boundaries.
  - Acceptance — Replay fresh, deferred legacy, migrated and cloud-unavailable scenarios through isolated real binaries. Require correct CLI and MCP output, GUI evidence, backup parity and zero cross-account effects.
  - Independent audit — Compare clients to the single Runtime authority. Reject direct first-party DB access, parallel state machines or untested LAN and owner checks.

## 7. [M26 · Mixed-version qualification and rollout](https://github.com/risense-ai/respire/milestone/26)

Require independent evidence for the exact packaged candidate. Gate #412 — All required cells pass, with old-only service, bidirectional edits, zero business leaks, bounded cost and rehearsed recovery. A GO recommendation permits no deployment.

- [ ] 7.1 [M26.01 · #406](https://github.com/risense-ai/respire/issues/406) Replay old clients against unchanged cloud
  - Requires — #405
  - Scope — pinned old binaries and server fixture
  - Goal — Qualify old-only service before and after candidate traffic.
  - Acceptance — On the unchanged isolated server, run every pinned old family through login, write, fetch, edit, delete and incremental refetch before and after a candidate session. Require matching capabilities and expected data.
  - Independent audit — Verify actual old package hashes and server identity. Reject substituted mocks, a reduced support roster and any new server configuration dependency.
- [ ] 7.2 [M26.02 · #407](https://github.com/risense-ai/respire/issues/407) Verify both directions and old-client edits
  - Requires — #405
  - Scope — mixed-version E2E harness
  - Goal — Verify both cross-version directions including real old-client rewrites.
  - Acceptance — Run old to new to old and new to old to new on separate libraries. Edit and reparent through the old binary. Independently compare full records, types, unknown fields, diary and tombstones after each hop. Zero silent loss.
  - Independent audit — Distinguish #363 baseline limitations from regressions. For an unrepresentable edit require a visible conflict with the complete original recoverable before loss. Otherwise hold release.
- [ ] 7.3 [M26.03 · #408](https://github.com/risense-ai/respire/issues/408) Stress concurrent offline recovery
  - Requires — #405
  - Scope — multi-device sync E2E
  - Goal — Reconcile concurrent and interrupted work across devices.
  - Acceptance — Interleave offline writers, duplicate pages, late and lost replies, epoch change, delete versus edit and restore. Reopen both clients. Each effect converges or has an explicit recoverable conflict. V1 uses refetch and V2 one effect per operation. Replay first V2 negotiation and explicit snapshot reset with old receipts arriving late. Check new IDs, rebuilt parent chains, preserved history and zero duplicate effective edits.
  - Independent audit — Check intermediate states and recovered history against the independent ledger. Reject last-row-only comparisons, synthetic V1 idempotency or a new compensation daemon.
- [ ] 7.4 [M26.04 · #409](https://github.com/risense-ai/respire/issues/409) Verify privacy on deployed-equivalent storage
  - Requires — #405
  - Scope — isolated cloud test environment and client traces
  - Goal — Verify ciphertext-only business data in server-side sinks.
  - Acceptance — Inspect decoded requests, stored rows, history, logs, telemetry and backup snapshots on the pinned deployment equivalent. Demonstrate detection with a separate exposed control per sink. Require zero business markers and successful client decryption.
  - Independent audit — Check sink coverage and server image identity against #363. An inaccessible sink is UNTESTED. Reject source inspection alone or client-side assertions about server storage.
- [ ] 7.5 [M26.05 · #410](https://github.com/risense-ai/respire/issues/410) Recheck merged performance and simplicity
  - Requires — #405
  - Scope — Runtime and Client2 regression suite
  - Goal — Measure the final candidate and remove superseded paths.
  - Acceptance — Repeat #365 on matched hosts. Verify scoped plans, warm polls, 503 redaction, instance switch, deduplication and opt-out. Measure 1 MiB offline growth separately from 64 KiB acknowledged cleanup. Require every frozen budget, migration peak and compatibility justification.
  - Independent audit — Compare the net diff to #359. Trace write, upload, retry and restore. Reject duplicated validation, hidden full scans, dead adapters or unjustified clones, wrappers and workers.
- [ ] 7.6 [M26.06 · #411](https://github.com/risense-ai/respire/issues/411) Rehearse recovery and staged distribution
  - Requires — #405
  - Scope — release runbook and isolated platform builds
  - Goal — Rehearse packaged recovery and define stop ownership per platform.
  - Acceptance — On disposable profiles for each supported OS, stop conversion, preserve upgraded edits, restore a copy and demonstrate the unsupported-field hold. Record hashes, timings, stop owner and exact recovery outcomes.
  - Independent audit — Verify package identity and post-restore manifests. Reject live rollout, an assumed cloud restore or a rollback that discards later writes.
- [ ] 7.7 [M26.07 · #412](https://github.com/risense-ai/respire/issues/412) Decide release from independent evidence
  - Requires — #406, #407, #408, #409, #410, #411
  - Scope — release audit and subsystem references
  - Goal — Record an independent release recommendation for the exact tested candidate.
  - Acceptance — Reconcile evidence for all 51 preceding tasks and all compatibility cells. Re-run affected evidence on head changes. Recommend GO only for complete PASS results. A HOLD lists the blocking cases and keeps this gate open.
  - Independent audit — Independently replay a migration failure, a mixed edit and a privacy control. Reject waivers, stale results or automatic deployment. Actual release needs a separate decision.
