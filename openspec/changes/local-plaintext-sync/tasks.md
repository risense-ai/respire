# Delivery and acceptance

Plan only. Six issues, one milestone, Preview only. Merge in order. Each stage uses its predecessor's accepted behavior. Stage 4 tests legacy space conversion on isolated input. Stage 5 owns integrated profile upgrade. The final stage may close on integration evidence alone. No stage depends on a later stage. Prepare old-client evidence and sanitized samples in parallel.

## Shared review rules

- Before editing record the failing user case, real caller, root cause, allowed files, reuse and deletion list. Replace obsolete code in the same change. Keep one business implementation. A new file, field, guard, retry or cache needs a specific requirement or reproducer. No unrelated fixes, speculative fallback or scope expansion.
- Run existing entry points in isolated profiles. Fixtures supply data or transport replies only. Verify raw results. No test copy of production decisions, loosened assertions or hidden failures. Record parent and head results, rollback point and performance evidence. Carry unresolved issues back to the owning stage.
- Report production, test and documentation additions/deletions separately per PR and cumulatively. Estimates in lines: production +1,350–2,260 / −1,170–2,180, tests +600–1,000 / −200–500, documentation +80–150 / −50–150. Aim for production net ≤ +500 and about 3,000 additions overall. Above 500 production additions per PR or 2,500 cumulative, review the scope before proceeding. No artificial splitting or compressed code to meet estimates.
- For each Preview merge require independent file/function findings on the current head, bot PASS on that SHA, resolved discussions and applicable CI. Recheck changed code and baseline drift. Follow repository checks, isolated real-binary E2E and bilingual UI evidence where applicable. Verify the merge result. Count Done only after independent issue acceptance with linked evidence. A merge alone earns no credit.

## 1. [Store complete plaintext entries and capture edits atomically](https://github.com/risense-ai/respire/issues/452)

A 500-character preview loses the rest of a body. A ciphertext-only trigger misses plaintext edits. Extend memories and the existing outbox together.

**Allowed scope** — Runtime storage local.rs, schema, catalog, entries, resident, sync_schema.sql, revision and witness triggers, startup_schema and schema_version. Reuse MemoryEntry, current SQLite transactions and chunk writes. Add only missing fields and a local version. Establish fresh v2 storage and legacy open/backup guards. Leave conversion to PR 5.

**Production estimate** — +300–450 / −150–250 lines.

- [ ] 1.1 Write via the production LocalStore transaction in a fresh isolated database. Read full text with stock SQLite, close and reopen. Match long Unicode text, line breaks, metadata, nested extras and ordered links.
- [ ] 1.2 Three offline edits yield three immutable versioned snapshots with correct parents. Content, relationship and deletion changes advance the version. Reads and counters produce no outgoing edits.
- [ ] 1.3 Fail a queue insert and prove both writes roll back. Reject unsupported versions. Prove v0/v1 original rows and pending operations stay intact before conversion. No live cutover.

**Independent audit** — Trace put_inner_policy through capture. Account for each column and consumer. Verify one row mapping, one transaction, no duplicate write, schema probe per operation, full scan or test-only dispatcher. Review trigger replacement and backup boundaries.

## 2. [Seal queued versions and apply encrypted V1/V2 traffic](https://github.com/risense-ai/respire/issues/453)

A late receipt can clear a newer edit. Resealing after a lost reply can change the request for the same operation. Adapt only selection, sealing, inbound materialization and acknowledgement.

**Allowed scope** — Runtime storage local/sync.rs, sync/history.rs, required conflict conversions, app/src/sync.rs and crypto/src/engine.rs. Reuse sync_with_access, outgoing_through, acknowledge, apply_page, apply_legacy, existing retry limits and crypto.

**Production estimate** — +220–380 / −120–230 lines.

- [ ] 2.1 Run production sync_all in V1 and V2. Capture serialized requests and assert unique body, title and metadata markers are absent. Decrypt on the peer and verify exact values, both supported envelope formats and both directions with an old client.
- [ ] 2.2 Cross item and encrypted byte limits. Verify per-edit content and order. Lose a reply, restart and retry with identical op_id, envelope and nonce. Preserve the first durable sealed result before sending.
- [ ] 2.3 Race an upload with an edit including equal-time A→B→A. Late, duplicate or replaced receipts cannot clear newer work. Check raw pending rows, parent chain, reset and negotiation.
- [ ] 2.4 Exercise deletes, restore, conflict resolution and history. Check valid delivery alongside retained invalid histories, pull progress, restart and no plaintext fallback. V2 commits raw wire, decode error and cursor together. Preserve V1 failure semantics. Stop cross-account sends on logout or switch.

**Independent audit** — Trace real callers and raw queue before/after. Count blocked-prefix visits across batches and encrypted body reads. Reject duplicate selection, classification, acknowledgements, retries, permanent history stores or full rescans. Compare wire fields and server diff to baseline. A transport fixture alone cannot certify old-client interoperability.

## 3. [Use local records for CRUD, indexing and recall](https://github.com/risense-ai/respire/issues/454)

Local edits, review checks and recall currently depend on ciphertext or keys. Switch existing business callers to the shared plaintext writer and local version.

**Allowed scope** — Runtime app service, auth/runtime_memory, resident, retrieval, review and review_snapshot, necessary command engine and HTTP v1 business callers. Include diary, merge, retitle, metadata, tree, review, local import/export and model-index consumers.

**Production estimate** — +230–350 / −450–700 lines.

- [ ] 3.1 Run a real Runtime business entry with an isolated library and no cloud keys. Create, read, edit, relate, merge, review, append diary, import/export, delete, restore and purge. Verify permanent clear removes new content fields.
- [ ] 3.2 Compare same-model search and recall IDs. Change only the Unicode tail after character 500. Check immediate incremental refresh, removal, restart and cold reload.
- [ ] 3.3 Race two editors and check stale writes fail atomically. Verify zero encryption/decryption on ordinary local CRUD and recall.

**Independent audit** — Trace all ciphertext comparisons including diary CAS, model selection, review availability, witnesses and cache identity. Preserve remote revision semantics. Measure rows visited for one edit. Delete obsolete key arguments, wrappers and projections in this PR. Reject fake keys, parallel CRUD paths and Core algorithm changes.

## 4. [Decouple local spaces from cloud sign-in](https://github.com/risense-ai/respire/issues/455)

A plaintext database can still be inaccessible if space discovery or App::open requires a vault. Make local identity stable across restarts and account changes.

**Allowed scope** — Runtime space discovery, runtime_library, device_spaces, device_space_state, profile/session entry points, CLI startup, Client2 first launch and space creation. Reuse account authentication, scoped Runtime authorization, cloud key custody and recovery.

**Production estimate** — +220–400 / −300–600 lines.

- [ ] 4.1 Create and reopen local spaces offline through CLI and Client2 without login, keygen or synthetic credentials. Verify Runtime HTTP local access with existing bearer and grant checks.
- [ ] 4.2 Bind an existing local space deliberately, sync prior changes, log out, restart and continue locally. Missing cloud keys block sync with an explicit result.
- [ ] 4.3 Switch accounts and spaces. Verify stable identity, correct cache isolation and zero unintended uploads. Validate conversion of legacy claims/state on an isolated space and recovery of original ownership. PR 5 verifies whole-profile upgrade.

**Independent audit** — Trace desktopSpaceCreate and /v1/spaces separately through Runtime. Check profile, owner, generation and vault epoch fences on sync. Remove obsolete offline key setup. Reject dummy accounts, duplicate managers and broadened API access.

## 5. [Upgrade legacy libraries and restore backups without loss](https://github.com/risense-ai/respire/issues/456)

Versioned v1 databases currently fail the old == 0 upgrade guard. Backup schema digests can also reject old archives. Convert one verified copy using the shared reader and writer.

**Allowed scope** — Runtime startup_schema, schema_version, migration_backup, app migration, snapshot/restore, integration of space conversion from PR 4 and existing sanitized fixtures. Reuse Online Backup, original key recovery, validation, locking and publication.

**Production estimate** — +300–500 / −50–150 lines.

- [ ] 5.1 Run real product startup on populated v0 and v1 copies including committed WAL and pending edits. Identify v0 by columns and triggers. Verify pre-DDL backup, transactional quick_check, safe publication and idempotent v2 restart. Refuse newer formats.
- [ ] 5.2 Compare all IDs and fields, nested unknown values, relations in order, clocks, author versus owner, device data, deleted and recoverable bodies, purged tombstones, diary, grants, review, audit and other authoritative tables. Reopen spaces and verify recall.
- [ ] 5.3 Compare pending IDs, order, parents, base revisions, original ciphertext and nonce, history, conflicts and cursors. No synthetic edits, duplicate operations, business clock changes or spurious audit entries. Verify first sync and restart.
- [ ] 5.4 Inject missing keys, unreadable active data, disk exhaustion, interruption during conversion and at publication. Verify a complete recoverable database at each boundary. Preserve anomalous history verbatim and report it. Never silently discard a row.
- [ ] 5.5 Authenticate an old backup against its original manifest before upgrading the staged copy. Reopen it. Exercise rollback before new writes and protect post-upgrade edits from overwrite after new writes.

**Independent audit** — Compare source to destination independently using raw rows and existing decoders. Check WAL, backup usability, old schema checks, trigger behavior and recovery before/after commit. Reject best-effort share export, duplicate converters, per-row full scans and unrelated historical repairs.

## 6. [Qualify real clients and document local access](https://github.com/risense-ai/respire/issues/457)

Verify the complete user journey on the combined Preview tree. Limit changes to remaining interaction, help, documentation, proven dead code and necessary integration tests.

**Allowed scope** — Client2 UI, CLI help, field/backup/upgrade instructions and existing integration suites only. Return defects to the owning stage. If evidence alone completes this stage, record it in the issue without an empty PR.

**Production estimate** — +80–180 / −100–250 lines.

- [ ] 6.1 Exercise fresh install, offline CRUD/search/recall, stock SQLite and independent Agent read-only access, local export and consistent backup/restore with real Runtime, CLI and Client2.
- [ ] 6.2 Exercise legacy upgrade, sign-in and first sync, old↔new clients over supported V1/V2, network loss, multi-device delete/restore, logout, restart and failure recovery. Verify ciphertext-only business payloads on the wire against the existing service contract.
- [ ] 6.3 Run applicable Windows, Linux and macOS checks. Compare large-library startup, writes and recall to the same main baseline, data, hardware and model. Explain regressions and resolve material ones before acceptance.

**Independent audit** — Review the cumulative diff against pinned main including removed paths, code totals, protocol compatibility, migration and rollback evidence. Identify every tested build and outstanding platform or interoperability gap. Require real clients for final acceptance. No new feature, CI redesign or unrelated cleanup.
