# Preview delivery plan V2

[Project 5](https://github.com/orgs/risense-ai/projects/5) has 25 core issues across six milestones. Run M20 and M27 preparation in parallel. M21 requires the independent #366 PASS and the reviewed #447 preparation checkpoint, including full independent #445 PASS, not full closure of the remaining M27 issues. M22 includes transport. M21 covers fresh entry points and M24 covers migration and integrated access.

Each task requires independent PASS on its inputs. A dependency explicitly naming a preparation checkpoint requires independent review of that bounded preparation, not full issue or milestone closure. The linked legacy check numbers below retain **all** original acceptance cases and independent audits at [the frozen plan](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md). Use the owners, dependencies and sequencing here in place of the old graph. Apply the [11 requirements and evidence rules](acceptance.md) and [migration and rollback gates](migration.md) throughout. Historical observations alone cannot close a task.

Use one authoritative implementation. Exercise the real caller on isolated data. Each small Preview PR identifies the failing requirement, root cause, replacement, deletions, net production/test/docs lines, reproducer, expected and observed results and rollback. Require independent review, exact-head bot PASS, resolved discussions and applicable CI. Merge by commit into Preview only. No live conversion, server change or release.

## 1. [M20 · Baseline and compatibility](https://github.com/risense-ai/respire/milestone/20)

- [x] 1.1 [#361](https://github.com/risense-ai/respire/issues/361) Freeze the 11 requirements, field and wire inventory, #359 timings and resource budgets. Recompute a cap and trace each authority.
  - Requires — None
  - Original checks — [361](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L15-L20), [362](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L21-L26), [365](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L39-L44)

- [ ] 1.2 [#363](https://github.com/risense-ai/respire/issues/363) Pin the supported release roster, oldest V1, V2, Vault and envelope vectors, exact binaries and deployed-equivalent service revision, image, configuration and capabilities. Replay old-only edits, rejection and pending history. Missing operator evidence blocks passage.
  - Requires — #361
  - Original checks — [363](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L27-L32)

- [ ] 1.3 [#366](https://github.com/risense-ai/respire/issues/366) Compare frozen reads, decrypted source and independent SQL. Require a clean match and detection of every corruption control. Independently replay the baseline and reconcile coverage and budgets.
  - Requires — #361, #363
  - Original checks — [364](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L33-L38), [366](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L45-L50)

## 2. [M27 · Cleanup before local integration](https://github.com/risense-ai/respire/milestone/27)

M27 preparation checkpoints cover deduplication of existing Preview paths and independent review of preparation. Each checkpoint records the exact head, changed existing callers, removed duplication, execution results and outstanding integration cases. Exercise changed existing callers on isolated data; share their implementation with tests. Do not add fixture business dispatch, dormant public APIs or a parallel store to simulate later integration. A preparation checkpoint does not establish structured local operation or close its cleanup issue. #442–#444, #446 and #447 retain their deferred full acceptance obligations until the real entry tests and integrated audits below pass. #445 requires full independent real-sync acceptance before the #447 preparation checkpoint; it is not a preparation checkpoint or a deferred obligation. The full schema/write/reopen checks from #442 belong to #367 and #371, transaction and lifecycle checks from #443 and #446 to #371, and recall checks from #444 to #373. These remain required acceptance cases, with integrated independent audits at #374, #387 and #397 and final qualification at M26. Neither a reviewed preparation checkpoint nor this ordering correction changes a task's acceptance state or waives #363, #366, the 11 requirements, isolation, migration or rollback gates.

- [ ] 2.1 [#441](https://github.com/risense-ai/respire/issues/441) R01. Archive #414 unmerged. Pin both heads and audit the graph, retained branch, reviews and evidence for bulk imports.
  - Requires — None

- [ ] 2.2 [#442](https://github.com/risense-ai/respire/issues/442) R02. Deduplicate existing SQLite initialization, record and invalidation helpers; remove fixture algorithms where the existing normal implementation can serve tests. Independently review preparation and its changed existing callers. Full shared structured schema, typed write/read, reopen, ordered links, unknown fields, read-only view and trigger ownership are required at #367 and #371 once the normal entry path is ready.
  - Requires — #441

- [ ] 2.3 [#443](https://github.com/risense-ai/respire/issues/443) R03. Deduplicate existing schema-mode probes and scoped edit transaction helpers without introducing structured business dispatch. Verify changed existing callers and preserve refusal and rollback behavior. Once #367 provides the real entry path, #371 requires generation-scoped mode resolution and the full shared transaction, tombstone, live-prefix, ambiguity, restore, purge, expiry, account-isolation, pending-history and probe-count acceptance.
  - Requires — reviewed #442 preparation checkpoint

- [ ] 2.4 [#444](https://github.com/risense-ai/respire/issues/444) R04. Deduplicate existing recall projection and decoding where behavior is preserved; independently review preparation through existing callers. The complete decoded entry through recall_catalog to Core, removal of truncation and redundant decrypt, Unicode bodies, cold and incremental reads, reopen and delete against installed indexes without Vault remain required at #373 after #371.
  - Requires — reviewed #442 preparation checkpoint

- [ ] 2.5 [#445](https://github.com/risense-ai/respire/issues/445) R05. Replace the standalone classifier with real acknowledge and sync calls. Trace pending selection and sealing, late receipts, blocked-prefix reads over multiple batches, valid delivery, pull, conflicts, restart and tombstones. Preserve V1/V2 and reject false receipts or unbounded retries.
  - Requires — #441

- [ ] 2.6 [#446](https://github.com/risense-ai/respire/issues/446) R06. Metadata may proceed after #441. Collapse duplicate readers, preserve quarantine, distinguish absent keys from unreadable values and prove epoch and queue preservation. Deduplicate existing compound-edit and binding reads after #443 and exercise changed existing writes. Full structured transaction, binding-read counts, duplicate retirement and rollback acceptance remains required at #371, with identity and receipt replay at #375. Reproduce failures on the parent and fixes on the head.
  - Requires — #441 for metadata, reviewed #443 preparation checkpoint for existing compound-edit preparation

- [ ] 2.7 [#447](https://github.com/risense-ai/respire/issues/447) R07. Require the reviewed V2 OpenSpec revision. Independently trace changed existing Preview read, write, delete, recall, sync, failure and recovery paths against #359 and c880536b. Account for all deletions and cumulative production, test and documentation changes; check reviews, CI and rollback evidence. Record the reviewed preparation checkpoint without requiring the later structured entry path or full cleanup issue closure. Record each outstanding integration check under #367, #371 or #373 and its phase audit; preparation evidence cannot close those checks.
  - Requires — #441, full independent #445 PASS, and reviewed preparation checkpoints for #442, #443, #444 and #446

## 3. [M21 · Structured local operation and fresh startup](https://github.com/risense-ai/respire/milestone/21)

- [ ] 3.1 [#367](https://github.com/risense-ai/respire/issues/367) Separate network types, install the additive schema, round-trip all fields and verify the read-only memory_entries view with stock SQLite. Preserve legacy tuples and unknown values. Complete #442's shared normal/test schema and typed record path, including write, reopen, ordered links, unknown fields and read-only results.
  - Requires — independent #366 PASS and reviewed #447 preparation checkpoint
  - Original checks — [367](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L56-L61), [368](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L62-L67), [369](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L68-L73), [370](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L74-L79)

- [ ] 3.2 [#371](https://github.com/risense-ai/respire/issues/371) Route CRUD, diary, review, reparenting, restore, purge and expiry through one writer. Validate invalidation and witness inputs, exact rollback, no echoes and zero Vault calls on fresh and converted-shape fixtures. Complete #442's trigger ownership and #443/#446's real transaction acceptance: resolve schema mode once per opened generation, share the scoped edit transaction, check exact tombstones against live prefixes and ambiguity, account isolation, pending history, binding-read counts, duplicate retirement, rollback and probe counts.
  - Requires — #367
  - Original checks — [371](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L80-L85), [372](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L86-L91)

- [ ] 3.3 [#373](https://github.com/risense-ai/respire/issues/373) Compare same-model recall IDs across restart. Edit a Unicode tail and delete. Verify scoped row visits, lock duration and fresh results without reload or decrypt. Complete #444's normal recall_catalog-to-Core path with the complete decoded entry, removal of duplicate projection, truncation and decrypt, and cold/incremental reads, reopen and delete against installed indexes without Vault.
  - Requires — #371
  - Original checks — [373](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L92-L97)

- [ ] 3.4 [#374](https://github.com/risense-ai/respire/issues/374) Audit fresh libraries only. Exercise keyless startup, optional account binding, offline spaces, contract and generated consumers, CLI, MCP, sync controls, portable backup and read-only agents. Verify owner admission and no Vault calls. Defer migration-dependent entry points and the integrated access audit to #397.
  - Requires — #373
  - Original checks — [374](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L98-L103), [398](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L262-L267), [399](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L268-L273), [400](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L274-L279), [401](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L280-L285), [403](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L292-L297), [404](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L298-L303)

## 4. [M22 · Durable edits and encrypted sync](https://github.com/risense-ai/respire/milestone/22)

- [ ] 4.1 [#375](https://github.com/risense-ai/respire/issues/375) Choose identity before capture. Compare scoped operation ID and sequence with a counter across equal times, ABA, recreation, restart and delayed receipts. Capture immutable versions in the write transaction. Check late, duplicate and invalid acknowledgements through the real owner and compare raw queue state.
  - Requires — #374
  - Original checks — [376](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L115-L120), [375](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L109-L114), [377](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L121-L126)

- [ ] 4.2 [#378](https://github.com/risense-ai/respire/issues/378) Verify queue ancestry, finite boundaries, conflict identity, retention and recovery before transport replay. Exercise splits, restart, rebase and reset. Measure offline growth separately from acknowledged cleanup. Keep restore references for the transport replay in #387.
  - Requires — #375
  - Original checks — [378](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L127-L132), [379](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L133-L138), [380](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L139-L144)

- [ ] 4.3 [#381](https://github.com/risense-ai/respire/issues/381) Seal once and constrain all upload adapters before V1 fallback. Validate byte limits and retained oversize work, authenticated V2 pages, V1 pull and receipts, exact retries and no downgrade.
  - Requires — #375
  - Original checks — [381](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L150-L155), [382](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L156-L161), [383](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L162-L167), [384](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L168-L173)

- [ ] 4.4 [#387](https://github.com/risense-ai/respire/issues/387) After both paths pass, replay original check 385 for conflict restore and history from #378 with #381 transport. Prove ciphertext-only egress, validate each sink control and audit the unchanged cloud contract.
  - Requires — #378, #381
  - Original checks — [385](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L174-L179), [386](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L180-L185), [387](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L186-L191)

## 5. [M24 · Lossless migration and integrated entry points](https://github.com/risense-ai/respire/milestone/24)

- [ ] 5.1 [#388](https://github.com/risense-ai/respire/issues/388) Classify before writes, verify legacy authority and unlock once. Publish a verified atomic online backup before DDL. Refuse unknown schemas and unreadable authority.
  - Requires — #387
  - Original checks — [388](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L197-L202), [389](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L203-L208), [390](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L209-L214)

- [ ] 5.2 [#391](https://github.com/risense-ai/respire/issues/391) Convert full records, pending versions, history and auxiliary authority in one transaction. Check independent manifests, triggers, versions, quick_check, idempotence and rollback.
  - Requires — #388
  - Original checks — [391](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L215-L220), [392](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L221-L226), [393](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L227-L232), [394](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L233-L238)

- [ ] 5.3 [#395](https://github.com/risense-ai/respire/issues/395) Inject crashes, contention and disk exhaustion at each boundary. Verify detached restore and downgrade on copies, reopen twice and retain originals and later writes.
  - Requires — #391
  - Original checks — [395](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L239-L244), [396](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L245-L250)

- [ ] 5.4 [#397](https://github.com/risense-ai/respire/issues/397) Integrate Client2 first run and migration, space handoff and every migration-dependent entry point from original checks 398–405 deferred by #374. Run the full original 405 access and authorization audit and migration matrix on supported hosts, including bilingual UI evidence.
  - Requires — #395
  - Original checks — [405](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L304-L309), [402](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L286-L291), [397](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L251-L256)

## 6. [M26 · Mixed-version qualification and release decision](https://github.com/risense-ai/respire/milestone/26)

- [ ] 6.1 [#406](https://github.com/risense-ai/respire/issues/406) Replay packaged clients both ways against the unchanged deployment equivalent. Exercise concurrent offline edits, conflicts and recovery. Inspect server-side privacy sinks with positive controls. Silent loss blocks release.
  - Requires — #397
  - Original checks — [406](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L315-L320), [407](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L321-L326), [408](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L327-L332), [409](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L333-L338)

- [ ] 6.2 [#410](https://github.com/risense-ai/respire/issues/410) Repeat frozen budgets on matched hosts. Audit the net diff, row visits, copies, polling and telemetry. Remove temporary paths and justify each retained compatibility path.
  - Requires — #397
  - Original checks — [410](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L339-L344)

- [ ] 6.3 [#412](https://github.com/risense-ai/respire/issues/412) Rehearse recovery and staged distribution on disposable copies. Reconcile the other 24 tasks and every matrix cell. Independently replay migration failure, mixed edit and privacy control. Record HOLD or GO. Release requires a separate decision.
  - Requires — #406, #410
  - Original checks — [411](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L345-L350), [412](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/tasks.md#L351-L356)
