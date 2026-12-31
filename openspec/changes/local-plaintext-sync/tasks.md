# Delivery and acceptance

Preview only. #461 is retired. Start each change from current Preview (reset baseline 257198f1). #469 → storage and business slices (#454) → verified activation (#454 + #456) → offline identity and consent (#455) → real clients (#457). Keep #462 frozen as reference.

Run 5.1–5.5 on the activation candidate before merging it. Repeat on Preview before closing #456. Prepare isolated original-login profiles and matching backups in parallel. Run full keyless 3.1 on the identity candidate before merging it, then on Preview before closing #454. Neither candidate depends on its own merge. Require 4.1–4.3 before closing #455. Only independent acceptance counts.

Each slice must build and preserve current behavior on its own base. Keep live legacy startup until the complete reader and writer can switch together. If a slice requires a second implementation or breaks existing profiles, split out the shared primitive first and defer the switch. No temporary flags, duplicate writers, ranking changes, cloud changes or wire changes. Use real entry points and preserve prior assertions. Record the failing case, affected files, reused code, deletions, rollback, production/test/docs deltas and actual head. Aim for 5–15 files and ≤200 production additions per PR. Re-audit above 300, stop and re-scope above 500 or 2,500 cumulative. Existing stage estimates remain cumulative. Require independent review, exact-head robot PASS, resolved threads and CI. Retest after merging.

P1 exit requires #469 merged and retested on Preview. Require v3 on fresh and converted stores, explicit purge intent on rows and queued versions, preserved ambiguous history through ACK, refusal of unsafe restore/send, unchanged wire and rollback. Reconcile its +256/−121 production and +141/−34 test delta before further edits.

P2–P5 are preparation checks. Exercise P2 on the real detached writer. For P3–P5 run existing encrypted entry points as controls. Merge only independently useful shared operations with real callers and equivalent behavior. If none qualify, keep the comparison as evidence and skip the PR. Defer every incompatible caller switch, live plaintext assertion and zero-body-crypto acceptance to P6. Before P6 list each root, child, restore and recovery caller, its lock, reused converter, removed code and measured delta. Stop for redesign if the atomic switch would require a giant PR.

P6 and P7 must each prove that unbound or unconfirmed local edits cannot be uploaded by manual or background sync. Before P7 merges run A → logout → offline edit → B, cancellation, wrong target and cold restart. Inspect outgoing requests and pending rows. Require zero unauthorized pushes. P8 alone enables affirmative import. Recheck both refusal and approval on its head.

Budget checkpoint from 58f03bf9 to 257198f1 by file: Runtime production/manifests including inline tests +738/−131, dedicated Runtime tests +1,483/−1, docs +304, fixture script +106 and encoded images +381. Total +3,012/−132. Original test, docs and overall addition targets are already exceeded. Keep them as historical estimates. Reuse existing tests and justify every additional case by a demonstrated gap. Reconcile net and cumulative totals before each PR. Slice estimates cover remaining work only. P6 requires the caller inventory before an estimate is accepted.

| Slice | Reuse and scope | Acceptance and audit | Production additions (estimate) |
|---|---|---|---|
| P1 · #469 | Classify v2 deletion history in bounded sequence order. Finish each read before updating that batch in the migration transaction. | Cross multiple batches, verify every sequence, ambiguous rows, sealed bytes, restart and rollback. Audit the active cursor lifetime and queue order. | ≤30 additional after scope review |
| P2 · Local rows | Reuse entry, decode_entry, entry_projection and put_entry. Preserve row owner, version and index data. Reuse the existing transaction boundary. | Race stale writes and roll back a failed second edit. Check single and grouped writes, one outbox version per edit, no nested BEGIN or duplicate row model. | 50–90 |
| P3 · CRUD | Trace memory_operations and command callers. Pin existing CRUD output before replacing local seal/open in P6. | Create, read, edit, delete, restore and purge via real callers. Verify full Unicode, metadata, stale edits, authorization and unchanged output. Audit owner versus author. | 40–70 |
| P4a · Relations | Reuse store_related and merge. Check the indexing result against the stored artifact. | Verify reciprocal edges, parent changes, index_state and transaction rollback. Audit redundant body reads and metadata checks. | 25–45 |
| P4b · Other writes | Reuse diary, review and import/export transactions. Inventory ciphertext comparisons for version checks at P6. | Exercise concurrent append, review, import rollback and round trip. Audit clocks, pending history and duplicate logic. Split independently testable callers if needed. | 35–55 |
| P5 · Retrieval | Keep catalog selection, index policy and existing Core ordering. Read selected bodies only. | Compare same-model ties, top-k, tail edits after character 500 and cold reload. Trace rows visited. Verify zero ordinary body crypto at P6. Reject post-sorting or full rebuild workarounds. | 30–45 |
| P6 · Activation with #454 | Publish the verified copy under the existing lock for root, child and restore. Activate compatible callers together. | Require 5.1–5.5 on isolated authenticated v0/v1 profiles and v2 copies. Verify original manifests, first write, failures, rollback and post-write protection. Audit WAL, backup, fields and pending ciphertext independently. | pending inventory |
| P7 · Offline identity | Reuse profile ownership, legacy claim discovery and credential custody. Remove ordinary local session requirements. | Run 3.1 and 4.1 through Runtime, CLI and Client2. Reopen old and new spaces after logout. Audit all three #462 ownership findings and preserve access checks. | 100–200 |
| P8 · Consent | Bind only the verified target after explicit approval. Replay necessary behavior from the 17-file candidate against the new base. | Run 4.2–4.3 with A/B/A, refusal, automatic and manual sync, wrong target and restart. Assert zero unauthorized uploads, stable identity, original data and encrypted approved transfer. Audit recovery if target UUID changes. | 80–180 |
| P9 · Qualification | Run 6.1–6.3 on merged binaries. Update only proven help or documentation gaps. | Check real released old/new clients both ways, stock SQLite and Agent reads, backup recovery, three platforms and performance versus main. Route defects to their owners. | 0 by default |

#452 and #453 were accepted on Preview via #459 and #460. Checklists define repeatable tests. Project #6 tracks acceptance.

Before resuming product changes, classify each changed file against 58f03bf9 and its PR base as keep, delete, restore or refactor. Link the reproducer and explain why the prior flow cannot be reused. Compare the actual Preview base and head. Treat joint results as regression leads only. Review production, test and documentation deltas separately.

## Shared review rules

- Before editing record the failing user case, real caller, root cause, allowed files, reuse and deletion list. Replace obsolete code in the same change. Keep one business implementation. A new file, field, guard, retry or cache needs a specific requirement or reproducer. No unrelated fixes, speculative fallback or scope expansion.
- Run existing entry points in isolated profiles. Fixtures supply data or transport replies only. Verify raw results. No test copy of production decisions, loosened assertions or hidden failures. Record parent and head results, rollback point and performance evidence. Carry unresolved issues back to the owning stage.
- Report production, test and documentation additions/deletions separately per PR and cumulatively. Estimates in lines: production +1,350–2,260 / −1,170–2,180, tests +600–1,000 / −200–500, documentation +80–150 / −50–150. Aim for production net ≤ +500 and about 3,000 additions overall. Above 500 production additions per PR or 2,500 cumulative, review the scope before proceeding. No artificial splitting or compressed code to meet estimates.
- For each Preview merge require independent file/function findings on the current head, bot PASS on that SHA, resolved discussions and applicable CI. Recheck changed code and baseline drift. Follow repository checks, isolated real-binary E2E and bilingual UI evidence where applicable. Verify the merge result. Count Done only after independent issue acceptance with linked evidence. A merge alone earns no credit.

## 1. [Store complete plaintext entries and capture edits atomically](https://github.com/risense-ai/respire/issues/452)

A 500-character preview loses the rest of a body. A ciphertext-only trigger misses plaintext edits. Extend memories and the existing outbox together.

**Allowed scope** — Runtime storage local.rs, schema, catalog, entries, resident, sync_schema.sql, revision and witness triggers, startup_schema and schema_version. Reuse MemoryEntry, current SQLite transactions and chunk writes. Add only missing fields and a local version. Establish fresh v2 storage and legacy open/backup guards. Leave conversion to #463.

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

## 5. [Upgrade legacy libraries and restore backups without loss](https://github.com/risense-ai/respire/issues/456)

Versioned v1 databases currently fail the old == 0 upgrade guard. Backup schema digests can also reject old archives. Convert one verified copy using the shared reader and writer.

**Allowed scope** — Runtime storage migration, schema, catalog and backup primitives, original snapshot/manifest verification and isolated tests. Activation belongs to P6. Limit sync edits to shared predicates and separation of schema from business backfill.

**Converter gate · #463** — Provide one authenticated detached-copy converter on current Preview. Keep live startup, restore publication and business writes on their existing paths. Move activation hunks and post-cutover assertions together to P6. Use the baseline legacy row decoder and shared field projection. Compile independently of P6–P8.

- [ ] Compare populated v0/v1, committed WAL, archives and pending chains before and after detached conversion. Verify original manifests first. Reject unsupported shape, ambiguous queue heads, bad keys and corrupt rows without writing the original. Replay the original ACK and restart. Verify the baseline still opens and writes its original format.
- [ ] Audit every trigger and column, preservation of unknowns, and query plans for bounded batches. Retain the original missing-dirty/queue negative case. Remove duplicate mappings or inferred edits.

**Production estimate** — +300–500 / −50–150 lines.

- [ ] 5.1 Run real product startup on populated v0 and v1 copies including committed WAL and pending edits. Identify v0 by columns and triggers. Verify pre-DDL backup, transactional quick_check, safe publication and idempotent local v3 restart. Refuse newer formats.

- [ ] Compare empty, soft-deleted and purged records on upgrade from Preview v2. Check original sealed bytes, ambiguous history, DDL rollback and local v3 restart independently of wire V1/V2.
- [ ] 5.2 Compare all IDs and fields, nested unknown values, relations in order, clocks, author versus owner, device data, deleted and recoverable bodies, purged tombstones, diary, grants, review, audit and other authoritative tables. Reopen spaces and verify recall.
- [ ] 5.3 Compare pending IDs, order, parents, base revisions, original ciphertext and nonce, history, conflicts and cursors. No synthetic edits, duplicate operations, business clock changes or spurious audit entries. Verify first sync and restart.
- [ ] 5.4 Inject missing keys, unreadable active data, disk exhaustion, interruption during conversion and at publication. Verify a complete recoverable database at each boundary. Preserve anomalous history verbatim and report it. Never silently discard a row.
- [ ] 5.5 Authenticate an old backup against its original manifest before upgrading the staged copy. Reopen it. Exercise rollback before new writes and protect post-upgrade edits from overwrite after new writes.

**Independent audit** — Compare source to destination independently using raw rows and existing decoders. Check WAL, backup usability, old schema checks, trigger behavior and recovery before/after commit. Reject best-effort share export, duplicate converters, per-row full scans and unrelated historical repairs.

## 3. [Use local records for CRUD, indexing and recall](https://github.com/risense-ai/respire/issues/454)

Local edits, review checks and recall currently depend on ciphertext or keys. Switch existing business callers to the shared plaintext writer and local version.

**Allowed scope** — Runtime business callers and existing storage projections, plus the single startup, child-space and restore activation boundary transferred from #463. Preserve existing authorization, retrieval policy and Core behavior.

**Cutover gate · P6** — After #463, activate the converter under existing ownership and credentials for root, existing device databases, new spaces, snapshot and archive restore. Keep legacy claim/state discovery usable through P7. Reuse one locked backup, validation and publication path. Test each reader and writer on the resulting format before rollout.

**Scope reset after independent review of d7e57977 and the local delta**

- Restore catalog-first selection for bounded chains and deduplication. Reuse the same eligibility and readiness checks across App, CLI and sharing. HTTP keeps cursor validation, source revisions and the original snapshot order. Exercise excluded malformed bodies, selected failures, ties and stale cursors.
- Remove duplicated association checks and redundant materialization. Preserve reverse edges, owner, index artifacts, exact IDs, transaction rollback and error semantics. Keep the shared merge implementation. Reject ranking, identity, model, server and protocol changes here.
- Review storage safety separately from caller cleanup. Keep verified activation, version checks, receipt/history replay and immutable queued state together where required for correctness. No combined push of the unaudited working tree. Require a fresh base/head diff, targeted tests and a deletion ledger before each focused submission. Original budgets and merge gates still apply.

- [ ] Start from the original App list/search snapshot flow. Replace only the encrypted input with typed records. Keep resident indexing at existing callers. Compare old and new ordered IDs at k=1 and k=10 with ties, real models, incremental edits, cold restart and unchanged heat. Reject ranking changes, post-sort patches and per-edit full rebuilds. Check latency, rows visited and artifact reuse on reparenting.
- [ ] Execute 5.1–5.5 at actual startup and restore, including old child spaces, first accepted write, rollback and restart. Reproduce interrupted_restore_has_recoverable_original_image and scoped_archive_over_loopback. Verify legacy tags, access checks and pending wire bytes. Prove ordinary business operations use zero body crypto.

**Production estimate** — +230–350 / −450–700 lines.

- [ ] 3.1 Run a real Runtime business entry with an isolated library and no cloud keys. Create, read, edit, relate, merge, review, append diary, import/export, delete, restore and purge. Verify permanent clear removes new content fields.
- [ ] 3.2 Compare same-model search and recall IDs. Change only the Unicode tail after character 500. Check immediate incremental refresh, removal, restart and cold reload.
- [ ] 3.3 Race two editors and check stale writes fail atomically. Verify zero encryption/decryption on ordinary local CRUD and recall.

**Independent audit** — Trace all ciphertext comparisons including diary CAS, model selection, review availability, witnesses and cache identity. Preserve remote revision semantics. Measure rows visited for one edit. Delete obsolete key arguments, wrappers and projections in this PR. Reject fake keys, parallel CRUD paths and Core algorithm changes.

## 4. [Decouple local spaces from cloud sign-in](https://github.com/risense-ai/respire/issues/455)

**Ownership boundary** — Start from the verified P6 tree. Reuse its reader, writer and upgrade path. Remove remaining local session requirements only here. Verify existing owners, bound restart and logout without introducing alternate identities, another converter or retrieval changes.

A plaintext database can still be inaccessible if space discovery or App::open requires a vault. Make local identity stable across restarts and account changes.

**Allowed scope** — Runtime library and profile ownership, existing space claim/state, login publication, affected local operations, CLI and Client2 lifecycle. Reuse credential custody, authorization checks and database conversion.

**Identity gate · P7–P8** — After P6, separate local readiness from verified cloud credentials. Use the existing profile and authorization paths. Migrate sealed space claims and selection state with original credentials before publishing new identity records. Reuse the database opener from P6.

- [ ] Compare space IDs, names, selection, ownership and grants before and after migration, interruption and retry. Missing proof must surface a recoverable error. Never silently present an empty space list.
- [ ] Trace local UUID, verified cloud account, persisted owner and author separately through split/deepen, login, invites, import, sync and logout. Reject a union of identities as authorization. Verify explicit binding with pre-existing edits and retries, preserving authors, operation chain and sealed bytes. Test account A → logout → offline writes → restart → account B with zero cross-account access or uploads.
- [ ] Run the complete 3.1 keyless journey through real CLI, Client2 and Runtime, including authenticated review confirmation where required. Retest the old-space writer, bound restart, full logout and unavailable cloud keys.

**Production estimate** — +220–400 / −300–600 lines.

- [ ] 4.1 Create and reopen local spaces offline through CLI and Client2 without login, keygen or synthetic credentials. Verify Runtime HTTP local access with existing bearer and grant checks.
- [ ] 4.2 Bind an existing local space deliberately, sync prior changes, log out, restart and continue locally. Missing cloud keys block sync with an explicit result.
- [ ] 4.3 Switch accounts and spaces. Verify stable identity, correct cache isolation and zero unintended uploads. Validate conversion of legacy claims/state on an isolated space and recovery of original ownership. Verify whole-profile recovery on the integrated tree.

**Independent audit** — Trace desktopSpaceCreate and /v1/spaces separately through Runtime. Check profile, owner, generation and vault epoch fences on sync. Remove obsolete offline key setup. Reject dummy accounts, duplicate managers and broadened API access.

## 6. [Qualify real clients and document local access](https://github.com/risense-ai/respire/issues/457)

**Qualification boundary** — Record released-client builds, database origins and actual bidirectional encrypted requests. Report local Preview fixtures separately. Return any failure to its owning stage without adding production compatibility code here.

Verify the complete user journey on the combined Preview tree. Limit changes to remaining interaction, help, documentation, proven dead code and necessary integration tests.

**Allowed scope** — Client2 UI, CLI help, field/backup/upgrade instructions and existing integration suites only. Return defects to the owning stage. If evidence alone completes this stage, record it in the issue without an empty PR.

**Release evidence gate** — After P1–P8 land on Preview, replay the original failing cases against final binaries. Compare pinned main and Preview on identical inputs. Verify SQLite readability, legacy space inventory, ordered search and recall, first binding, logout, account changes, backup recovery and real old/new clients in both directions. Record missing platform or model evidence as open. Return regressions to their owning issue.

**Production estimate** — +80–180 / −100–250 lines.

- [ ] 6.1 Exercise fresh install, offline CRUD/search/recall, stock SQLite and independent Agent read-only access, local export and consistent backup/restore with real Runtime, CLI and Client2.
- [ ] 6.2 Exercise legacy upgrade, sign-in and first sync, old↔new clients over supported V1/V2, network loss, multi-device delete/restore, logout, restart and failure recovery. Verify ciphertext-only business payloads on the wire against the existing service contract.
- [ ] 6.3 Run applicable Windows, Linux and macOS checks. Compare large-library startup, writes and recall to the same main baseline, data, hardware and model. Explain regressions and resolve material ones before acceptance.

**Independent audit** — Review the cumulative diff against pinned main including removed paths, code totals, protocol compatibility, migration and rollback evidence. Identify every tested build and outstanding platform or interoperability gap. Require real clients for final acceptance. No new feature, CI redesign or unrelated cleanup.
