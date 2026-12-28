# Independent #412 reconciliation

**HOLD. Independent inventory reviewed and persisted by main on 2026-12-28 UTC.**

This file records all 51 preceding tasks and the retained compatibility-cell draft. Recorded acceptance is taken from the captured plan. Evidence summaries cite retained receipts or the qualification ledger and require their stated scope. Each task links to its canonical acceptance and records the evidence still to reconcile. This inventory closes no additional issue or acceptance gate.

## Exact source and review identities

| Role | Identity | Evidence boundary |
| --- | --- | --- |
| Candidate/main integration snapshot | `5ea8893fb8e72062b2dcd6e986e8f224f0fe8ad4` | Local task/candidate HEAD observed when this draft began. Moving-head snapshot. |
| Product main baseline | `67d1dac36606546f55dbfd42adc0036266a7c6ed` | Clean main baseline, distinct from candidate integration. |
| Frozen #359 | `410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2` | Historical behavior and old writer source. |
| Dalton original rich fixture | `0a8992a8ebf35e99a4394684e6e75f2b905e066c` | Original fixture source review. Timestamp prerequisite was already integrated separately. |
| Dalton follow-up | `ae6144f813b7ca4b66fce43f7be55052f50489bf` | Current author HEAD read directly. Seven committed files match the reviewed source fingerprint. |
| Dalton seven-file SHA-256 | `f252c5e1071e3c3d717921834f3e2f1d635bab7fc1a4028e677d683dec5c00dc` | Source PASS for reported fixture P2 closure. Author now reports all six exact-source cases complete. Independent final receipt review now passes its bounded checks. Overall qualification HOLD remains. |
| Pinned tasks.md | SHA-256 `4017927c30684e9d1c256f91d4f203e9a544d4d07fb365f3043756c525b9996b` | Plan/ledger evidence only. |
| Live candidate qualification.md read for this draft | SHA-256 `bc6b067adcd5c9d403e987befb14d628c5936e093975fc4aace889b26e8ccb59` | Plan/ledger evidence only. |

Fingerprint construction processes preview-device.mjs, rich-cold-407.mjs, rich-unknown-407.mjs, rich-rewrite-407.mjs, rich-rewrite-407.test.mjs, rich-rewrite-407.md and sync-359.mjs in that order. Each entry hashes its repository-relative UTF-8 path, NUL, decimal byte length, NUL and exact file bytes. The committed follow-up was rehashed directly from git objects.

The closed source findings cover legacy local-memory eligibility plus server acknowledgement, retained-outbox inbox dependencies, full routing time/deletion checks, and single-write receipt aggregation with proxy-failure priority. Known three-mode order remains independent. Earlier failing captures remain retained. No final #407/#412 acceptance follows from source closure.

## Receipt register and package boundary

Receipts below are development-binary or test-executable evidence unless explicitly described as released historical assets. Presence and byte hashes were checked while creating this draft. Detailed assertions retain the preceding review or ledger attribution. No scanner, exporter or product binary was rerun. The subsequent #407 receipt review reran nine existing offline oracle controls, all passing.

| Receipt path | SHA-256 checked now | Recorded scope / source attribution |
| --- | --- | --- |
| `E:/respire-preview-targets/candidate/full-five-1067186.log` | `171ab6736903cb361b273ad692e3041c68fc9b057763ed99144d0cc0460953dc` | Five Windows library packages at 1067186, 844 pass. Ignored cases remain separate. |
| `E:/respire-preview-targets/candidate/recovery411-106/receipt.json` | `36a06a745efba8202aa9d833f377209f97e582ee6bfaa04bb642fac6621ae9b9` | Windows development App/Storage at 1067186 and Runtime 8420ad83. Rehearsal 11.969 s per ledger. |
| `E:/respire-preview-targets/candidate/handoff411-ebd2/receipt.json` | `10fcbc32c19c9fd8329260ae9d3404d848b19e6f4d7afe9fe0ff68aeaa7f1de1` | Windows App artifact ebd3610 and Runtime 8420ad83, five native publication boundaries. |
| `E:/respire-preview-targets/candidate/scan409-06/audit.json` | `dc5b7faeb5dbab7fcbec7fda7dc883f4e34a4650bcc2d7d5ba5edfd6ee18b2c3` | Bounded six-sink scan. Ledger attributes64ca28a0. Direct scan-invocation binary-hash receipt unresolved. Package/deployment HOLD. |
| `E:/respire-preview-targets/candidate/scan409-06/server-export.json` | `58d83733cc4bd0e33fe650e2939d2df4771604cbd7c2d588e43275ba47580212` | Data-only SELECT/COPY exporter manifest. Pauli offline exporter/count/control/multiset review PASS, reported by main. Data-only backup limitation retained. |
| `E:/respire-preview-targets/candidate/scan409-06-controls/controls.json` | `be6fc4d30dd2ec26e24732b394bf1d1aac5175318ad934ad71b4d4c4f5a02bf7` | Six exposed controls, one per sink. Pauli offline review PASS, reported by main, scoped to these six controls. |
| `E:/respire-preview-targets/candidate/golden-5f01.log` | `6c42837b1eb24e09a167b2d77e8ea83e685f0093fe712610f1a930ef841b16bf` | Nine Windows Golden cases on Runtime f67292c4. |
| `E:/respire-preview-targets/candidate/cli-mcp-9cbc.log` | `ff17b13cbc205af9cc420bed705ff3f634d416e188f1db487c69dfd5a08e871e` | Actual CLI/MCP bounded entry-point evidence. |
| `E:/respire-preview-targets/candidate/snapshots-c08ab.log` | `b540124910c56cb7e730c8a07359fd33bad8aa02fa453efa0e7462d0a8fcce5e` | Snapshot/backup bounded evidence predating later final-head changes. |

Additional retained paths and identities follow.

- #395 raw observations are `E:/respire-preview-targets/p395/evidence-3pyo9gle/observations.jsonl`, ledger SHA-256 `bba880c4acf95d4940826c4fe74a11163a1fe9f02820e2f0cd6885d2954c4f74`. The recorded optimized artifact followed 7ad4498/a524b32 and preceded later corrections.
- Known #407 capture is `D:/sources/repos-new/gh/respire/.worktrees/p407rewrite/respire/target/mixed407-isolated-b9efaa21-d265-4270-ab86-a4c110323305`. Three mode receipts record 12 HTTP 200 EXACT_REWRITE operations. Same-account failure remains in `target/mixed407-cohorts-d1406781-3357-46f6-a234-39cf6d73d77e`.
- Dalton reports earlier six unknown cases from run 56725. Those predate the final source safeguards. Author subsequently reported all six ae6144f cases complete with exit0, local13/13 with no skips and repository94 pass/one skip. The independent final receipt review below confirms the bounded raw-receipt outcomes and recorded native test totals. Repository verification retains author/main attribution. Final roots are target/407-safeguards-unknown-old-to-new-29bf202d-0bf4-400d-9ff2-6249df9c8cad and target/407-safeguards-unknown-new-to-old-6a3fef22-d12a-4bcc-8c0a-a27b06a0724a under p407rewrite/respire. Handoff manifest is target/407-handoff-ae6144f.json. Overall qualification remains HOLD.
- #409 retained review counted 453 markers, 67 nonempty requests, 891 rows across 20 tables, 750 history rows, 42 log lines across three files, one 511-byte telemetry event and 891 independent COPY rows. Six exposed controls detected their own sinks. Main reports Pauli independently passed offline controls, table counts and SELECT/COPY value multisets. This records that bounded review verdict. Backup is data-only and has no whole-cluster restore receipt.

| Binary | SHA-256 | Scope |
| --- | --- | --- |
| #359 old Runtime | `8510290dfa9fcb9904012bbb882163c8222cf040793d956c7e48372078d11ea7` | Historical writer used by known rich fixture. |
| Preview native privacy Runtime | `64ca28a02863d85b3d3c9331f80cac767fa3a1de25a304749353e3f0cbd886a2` | All three raw identity records in privacy-9cbc-native.log match. Main and independent comparisons resolved the draft attribution. scan409-06 immutable invocation pin remains unresolved. |
| Preview later Runtime | `8420ad8355cb641f52f07b97427bc28a59b58a631e928755e11dc3cf423a57b2` | Known rich run and #411 receipts, ledger source1067186. |
| Preview Golden Runtime | `f67292c42299f2b72a1f07714ffab6e4574bfc857ad2054e8ac164acb6b77bc4` | golden-5f01.log. |
| Earlier native Runtime | `e62364365f5daec046801ddf2808dc2c3744c034099941c15602bde9f54b12d9` | Ten reset/sync scenarios and earlier native identity evidence. |
| Fixture create CLI | `b66aa6f4b6008fe771e9431492d11ad7c834cda8870d2302eb1c3fa46e0eeb3c` | Author rich-fixture prerequisite CLI. |

## All 51 preceding tasks

Three tasks have recorded formal acceptance. Remaining evidence is scoped or unreconciled. Canonical tasks.md retains the full acceptance text. This table records evidence and remaining actions without duplicating it.

| Task | Recorded state | Source evidence | Replay / acceptance gap | Canonical task |
| --- | --- | --- | --- | --- |
| #361 Freeze the architecture and review rules | RECORDED ACCEPTED | Recorded accepted in tasks/ledger. Architecture document review. | Retain accepted document scope and original owner-path trace. Later product evidence has separate obligations. | [tasks.md L11](tasks.md#L11) |
| #362 Inventory every stored field and wire path | RECORDED ACCEPTED | Recorded accepted in tasks/ledger. Field and wire inventory. | Retain original inventory receipt. Reconcile later field/serializer additions against it. | [tasks.md L17](tasks.md#L17) |
| #363 Pin legacy readers and encrypted vectors | HOLD / UNRECONCILED | Historical roster, reader probes and package anchors. See compatibility table below. | Actual deployment attestation, supported floor, unresolved predecessor build sources and unexecuted family/platform cells. | [tasks.md L23](tasks.md#L23) |
| #364 Build a semantic comparison oracle | HOLD / UNRECONCILED | Frozen oracle replay after 7ad4498/a524b32 matched four heads, two ordered pending versions, eight links and 24 tables. Seventeen corruptions rejected, according to ledger. | Main frozen replay at 6b5664e passed three native cases and all 17 corruption controls. Dependency #363 remains open. Earlier stub-decryption raw harness alone is insufficient. | [tasks.md L29](tasks.md#L29) |
| #365 Measure the merged write and status paths | RECORDED ACCEPTED | Recorded accepted. Frozen 1k/100k write/status budgets. Later matched-host optimization receipts in ledger. | Keep frozen units/caps unchanged. Final measurements belong to #410. | [tasks.md L35](tasks.md#L35) |
| #366 Audit the baseline and approve the change boundary | HOLD / UNRECONCILED | Baseline evidence and phase summary retained. | Independent baseline gate remains conditional on #363/#364 and complete support cells. | [tasks.md L41](tasks.md#L41) |
| #367 Separate local records from network types | HOLD / UNRECONCILED | M21 structured/network type separation implementation recorded in phase ledger. | Task-specific negative compile receipt and consumer build identities have not been independently reconciled in this draft. | [tasks.md L52](tasks.md#L52) |
| #368 Define the additive structured schema | HOLD / UNRECONCILED | M21 schema implementation and conversion/Golden observations recorded. | Task-specific repeated-open schema/default/index receipts need exact source and fixture attribution. | [tasks.md L58](tasks.md#L58) |
| #369 Round-trip all business fields | HOLD / UNRECONCILED | Raw nested preservation e9952b2 and 7ad4498 optimization recorded. Golden parity and nested regressions passed their named scopes. | Reconcile full supplied fields/types/extensions, divergent inner/outer identities and later changed-head replay. | [tasks.md L64](tasks.md#L64) |
| #370 Publish the read-only memory_entries view | HOLD / UNRECONCILED | Golden stock-SQLite comparator reads are recorded. | Dedicated ten-column memory_entries WAL/deletion receipt and current schema identity need task-level attribution. | [tasks.md L70](tasks.md#L70) |
| #371 Move local operations to structured records | HOLD / UNRECONCILED | Structured CRUD, lifecycle, diary/review paths recorded. 5ea8893 retires sealed review writer. | The five-library5ea run now has846 passing and11 ignored, recorded below. Full lifecycle/expiry/remote-empty native and platform receipts still need exact attribution. | [tasks.md L76](tasks.md#L76) |
| #372 Update invalidation and witness inputs | HOLD / UNRECONCILED | Witness/invalidation implementation and phase-level receipts recorded. | Task-specific tail-change, counter/receipt zero-invalidation and repeated-purge witness receipts need attribution. | [tasks.md L82](tasks.md#L82) |
| #373 Refresh resident recall without decrypting | HOLD / UNRECONCILED | Keyless recall implementation and phase-level evidence recorded. | Resident update/restart and no-Vault/no-decrypt acceptance needs task-specific final-head receipt. | [tasks.md L88](tasks.md#L88) |
| #374 Audit the local store in isolation | HOLD / UNRECONCILED | M21 phase records structured CRUD, witness, keyless recall and nested parity. | Independent final combined-head gate and supported-platform evidence remain conditional. | [tasks.md L94](tasks.md#L94) |
| #375 Capture immutable pending snapshots | HOLD / UNRECONCILED | Immutable pending versions and ordered queue evidence recorded. | Reconcile current capture/commit rollback evidence after canonical capture and review-writer changes. | [tasks.md L105](tasks.md#L105) |
| #376 Separate local revisions from cloud cursors | HOLD / UNRECONCILED | Local identity/cursor separation and selected-sync fixes recorded. | Final-head local revision, cloud epoch/cursor, selection and logout evidence required. | [tasks.md L111](tasks.md#L111) |
| #377 Match receipts to the submitted revision | HOLD / UNRECONCILED | Delayed receipt and immutable snapshot coverage recorded. | Attribute stale/delayed acknowledgement and captured-boundary receipts to exact final executable. | [tasks.md L117](tasks.md#L117) |
| #378 Preserve queue ancestry through recovery | HOLD / UNRECONCILED | Reset original findings and follow-ups closed by source review at integrated 0448227/98d1a3c. | Final affected executable replay, pending receipts/resolutions, legacy V1 refetch/cursor and rollback evidence. | [tasks.md L123](tasks.md#L123) |
| #379 Rework conflict identity and retention | HOLD / UNRECONCILED | Conflict identity/retention and binding.local classification fixes recorded. | Final wrong-owner/selection, resolution and retained-original task receipts. | [tasks.md L129](tasks.md#L129) |
| #380 Audit transactional queue behavior | HOLD / UNRECONCILED | Independent transactional queue audit passed its recorded scope. | Complete prerequisite closure and final affected-head replay. | [tasks.md L135](tasks.md#L135) |
| #381 Seal outbound operations once on device | HOLD / UNRECONCILED | Captured-byte sealing and canonical-byte reuse integrated. fc35263/e0442a3 reviewed with identical output bytes. | Reconcile final captured upload byte identity, rollback and immutable-boundary execution. | [tasks.md L146](tasks.md#L146) |
| #382 Constrain every upload adapter | HOLD / UNRECONCILED | Three transport modes and selected admission tests recorded. | Final adapter identity/authority fences and no-local-projection egress attribution. | [tasks.md L152](tasks.md#L152) |
| #383 Apply V2 pages with authenticated decode | HOLD / UNRECONCILED | V2 page and typed metadata handling recorded. 9cbc7d0 production typed unsupported correction reviewed. | Final ordered page/authentication/partial failure receipts with exact binary and source. | [tasks.md L158](tasks.md#L158) |
| #384 Preserve V1 pull and acknowledgement semantics | HOLD / UNRECONCILED | V1 cursor/refetch reset fixes and all three route probes recorded. | Final-head V1 negotiation, replacement/ack and stale-marker rollback receipts. | [tasks.md L164](tasks.md#L164) |
| #385 Port conflict restore and history replay | HOLD / UNRECONCILED | Conflict/restore/history callbacks now revalidate authority. 98d1a3c preserves classify-only-when-not-refresh cleanup. | Final history pre-send/logout/selection and retained-original executable evidence. | [tasks.md L170](tasks.md#L170) |
| #386 Prove ciphertext-only egress | HOLD / UNRECONCILED | scan409-06 has full known-leaf three-route ciphertext checks and retained unknown refusal. | Keep Preview rich-delivery, #359 basic traffic and unknown refusal scopes distinct. Wider family/package cells remain. | [tasks.md L176](tasks.md#L176) |
| #387 Audit the frozen cloud contract | HOLD / UNRECONCILED | Pinned unchanged server source and three-mode isolated transport evidence. | Actual #363 deployment equivalence and complete historical family/platform matrix. | [tasks.md L182](tasks.md#L182) |
| #388 Classify existing libraries before writes | HOLD / UNRECONCILED | Golden nine-case replay includes populated onememory.db, selected filename and keyless restart. | Later source changes require affected replay. Broader platform/source-shape evidence still needs attribution. | [tasks.md L193](tasks.md#L193) |
| #389 Verify legacy authority and unlock once | HOLD / UNRECONCILED | Legacy unlock/custody and real native Go unlock receipts recorded. | Reconcile Vault variants and exact packaged host/runtime combinations at current head. | [tasks.md L199](tasks.md#L199) |
| #390 Publish an atomic rollback backup | HOLD / UNRECONCILED | Golden full backup parity and #395 interruption rehearsal recorded. | Final backup generation, WAL and failure evidence with exact artifacts. | [tasks.md L205](tasks.md#L205) |
| #391 Convert full records transactionally | HOLD / UNRECONCILED | Frozen converter parity and full raw nested preservation recorded. | Later affected converter/storage changes need explicit re-execution and full schema/source parity. | [tasks.md L211](tasks.md#L211) |
| #392 Carry pending operations across the cutover | HOLD / UNRECONCILED | Ordered pending migration, receipt and reset evidence recorded. | Final conversion pending eligibility/ancestry and no-forced-upload receipts. | [tasks.md L217](tasks.md#L217) |
| #393 Preserve history and non-memory authority | HOLD / UNRECONCILED | Golden 24-table comparator and migration/history preservation recorded. | Task-specific complete non-memory/history inventory and final changed-head receipt. | [tasks.md L223](tasks.md#L223) |
| #394 Commit only verified upgrades | HOLD / UNRECONCILED | Multi-store admission and publication boundary fixes integrated. | Current final-head receipt tying verified generation, claims/aliases and active selection to publication. | [tasks.md L229](tasks.md#L229) |
| #395 Exercise crash and disk failure recovery | HOLD / UNRECONCILED | Windows 48-case rehearsal, 63 backups, 96 cold opens, 18 interruptions. Raw observations SHA-256 listed below. | Source was after 7ad4498/a524b32 and before later corrections. Affected replay plus other supported OS remains. | [tasks.md L235](tasks.md#L235) |
| #396 Handle detached restores and downgrade | HOLD / UNRECONCILED | Recovery chain compares generations, queues, tombstones, ancestry and schema. | Exact final-head detached restore/downgrade and unsupported-field hold, including packaged copies. | [tasks.md L241](tasks.md#L241) |
| #397 Audit the full migration matrix | HOLD / UNRECONCILED | Migration audit and Windows Golden/recovery scopes recorded. | Supported OS/source/Vault/WAL/multispace matrix and per-boundary independent replay remain incomplete. | [tasks.md L247](tasks.md#L247) |
| #398 Separate local readiness from cloud unlock | HOLD / UNRECONCILED | a1aace5 native identity correction and 33f96a1 cold-keygen fix recorded. Real Windows Go native unlock/bridge/cold passed named binaries. | Later head/package and cross-platform replay. Keep missing/legacy library refusal distinct from local readiness. | [tasks.md L258](tasks.md#L258) |
| #399 Bind optional accounts to local spaces | HOLD / UNRECONCILED | Selected-sync admission, binding.local identity and reset fixes independently reviewed. | Final two-space bind/restart/concurrent edit and logout/expiry/account-switch execution attribution. | [tasks.md L264](tasks.md#L264) |
| #400 Expose readiness through supported contracts | HOLD / UNRECONCILED | Canonical metadata_code ABI correction 660e4c4 and typed 409 correction recorded. | Final old/new host/runtime contract and owner/LAN combinations need exact build receipts. | [tasks.md L270](tasks.md#L270) |
| #401 Enable CLI and MCP offline startup | HOLD / UNRECONCILED | Actual CLI/MCP receipt cli-mcp-9cbc.log. Later creation and snapshot work recorded. | Final CLI creation/snapshot changes and release-package executable replay. | [tasks.md L276](tasks.md#L276) |
| #402 Present first run and migration in Client2 | HOLD / UNRECONCILED | Client2 implementation is recorded at phase level. | Registered en/zh screenshot, migration defer/cancel/retry and actual Runtime receipts not individually reconciled here. | [tasks.md L282](tasks.md#L282) |
| #403 Separate sync settings from local deletion | HOLD / UNRECONCILED | Client2 account/sync implementation and phase-level evidence recorded. | Registered en/zh pending/unlock/expiry/sign-out/restart/account-switch receipts and screenshots need task-level reconciliation. | [tasks.md L288](tasks.md#L288) |
| #404 Support portable backups and agent reads | HOLD / UNRECONCILED | Portable backup, offline import/read and native snapshots recorded in snapshots-c08ab.log. | Final detached ownership, no-auto-bind/upload and portable/private grant distinction with packaged clients. | [tasks.md L294](tasks.md#L294) |
| #405 Audit user entry points and authorization | HOLD / UNRECONCILED | CLI/MCP, native identity, model switching and snapshots have bounded actual receipts. | All entry-point/platform/owner/LAN/UI combinations and integrated final-head replay remain open. | [tasks.md L300](tasks.md#L300) |
| #406 Replay old clients against unchanged cloud | HOLD / UNRECONCILED | Selected Windows old-only routes and scan409-06 before/after basic controls. | Every roster family before/after candidate; same-account post-rich failure unresolved. Fresh-account post-control does not close it. | [tasks.md L311](tasks.md#L311) |
| #407 Verify both directions and old-client edits | HOLD / UNRECONCILED | Known #359 cohort has 12 exact native title/parent rewrites across three modes. ae6144f source review closes fixture P2s. | Independent final six-case receipt review passes its bounded checks. Overall qualification HOLD remains. Wider families, diary/tombstones and same-account service remain HOLD. | [tasks.md L317](tasks.md#L317) |
| #408 Stress concurrent offline recovery | HOLD / UNRECONCILED | Ten actual Windows selected-sync/reset cases plus four Commands/six Storage reset cases on e6236436, according to ledger. | Final binary/platform concurrency, late receipts, first negotiation and reset execution remain required. | [tasks.md L323](tasks.md#L323) |
| #409 Verify privacy on deployed-equivalent storage | HOLD / UNRECONCILED | scan409-06 bounded six-sink capture and exposed controls. Pauli exporter offline controls/counts/multisets review PASS, per main. | Deployment/package/support scope remains HOLD. Do not infer rich old-client rewriting or unknown-write capability. | [tasks.md L329](tasks.md#L329) |
| #410 Recheck merged performance and simplicity | HOLD / UNRECONCILED | Matched 7/5-statement write budgets, zero warm snapshot incremental I/O, capacity cohorts, rich-capture cost sample and retired paths recorded. | Final merged matched-host resource/performance suite, ignored cases and package/platform caps. | [tasks.md L335](tasks.md#L335) |
| #411 Rehearse recovery and staged distribution | HOLD / UNRECONCILED | recovery411-106 and handoff411-ebd2 Windows development-artifact receipts. New packaged worker exists but its result is unreviewed here. | For each supported OS, stop conversion, preserve upgraded edits, restore a copy and demonstrate unsupported-field hold with actual package identities. Publication-boundary tests retain their narrower native scope. | [tasks.md L341](tasks.md#L341) |

## Final #407 independent receipt review

Committed ae6144f has direct parent0a8992a and exactly seven changed files. Committed bytes match f252c5e1. The reviewer rehashed all13 manifest-listed files, independently checked nine source raw payload/hash pairs, reconstructed all12 known edit results against their saved originals, verified six unknown native edit refusals and reopened the one product history export to compare all five envelope/raw fields. Nine existing offline controls passed with zero failures and no product execution. The retained native test log records13 pass/zero fail/zero skip. Known three-mode evidence precedes ae6144f and remains separately attributed. The manifest records Runtime8420ad83 and serverfb370b2. This offline review validates the retained manifest bytes, without re-attesting an overwritten executable or contacting the server.

Receipt roots are under `D:/sources/repos-new/gh/respire/.worktrees/p407rewrite/respire/target/`.

- Known root is `mixed407-isolated-b9efaa21-d265-4270-ab86-a4c110323305`.
- Unknown old-to-new root is `407-safeguards-unknown-old-to-new-29bf202d-0bf4-400d-9ff2-6249df9c8cad`.
- Unknown new-to-old root is `407-safeguards-unknown-new-to-old-6a3fef22-d12a-4bcc-8c0a-a27b06a0724a`.
- Initial handoff manifest `407-handoff-ae6144f.before-old-origin-summary.json` has SHA-256 `b27e6646a029b8a3f97d3ee73dda1a00342053e0cc3bfdac5d3447a212a6a87a`. Corrected `407-handoff-ae6144f.json` has SHA-256 `0cf71230f4c641b33df621ef37e53b5f4965ec71d7ce257bc6312f01af53a231`. Its old-origin summary now records all six actual refusals. Raw case receipts remain unchanged.

| Cohort / mode | Independently observed outcome | Receipt SHA-256 |
| --- | --- | --- |
| known / V1 batch | Four HTTP200 EXACT_REWRITE operations, both origins and return hops. | `dc6d54f3971a36b083a84256c1aadc0bcb5dd0ffb6888778bbbb97fd0f189f4d` |
| known / V1 single | Four HTTP200 EXACT_REWRITE operations, both origins and return hops. | `2e419e3e350e0f519d97833009189542dfd7e4cb61bf31bfe2f03c6e2b05053c` |
| known / V2 batch | Four HTTP200 EXACT_REWRITE operations, both origins and return hops. | `25a3ef0f3ff7c4501369b2c3788b90c6451d75c338bdb34f07c1b1acb2201a1a` |
| unknown-old-to-new / V1 batch | BASELINE_UNSUPPORTED; REMOTE_PRESENT / SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED / two native HTTP400 invalid_request REFUSED_WITH_ORIGINAL. | `33876276ec7933e43087c1279afb6c62dfd426a8a65dc02466022f8f95cb8bd0` |
| unknown-old-to-new / V1 single | BASELINE_UNSUPPORTED; REMOTE_PRESENT / SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED / two native HTTP400 invalid_request REFUSED_WITH_ORIGINAL. | `b20d963de6e289a551bf9ca802157cad167e70f834a814af7be0fda13bd25d45` |
| unknown-old-to-new / V2 batch | BASELINE_UNSUPPORTED; REMOTE_PRESENT / VISIBLE_OPAQUE_HISTORY; EXACT_PRODUCT_EXPORT; NOT_AN_ACTIVE_ROW / two native HTTP400 invalid_request REFUSED_WITH_ORIGINAL. | `daa2001576c11e8ccb41ece592bbed1e3e8a14df62ee8d11f51ee70cbe1a9855` |
| unknown-new-to-old / V1 batch | BASELINE_UNSUPPORTED; REMOTE_PRESENT / SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED / old edit UNTESTED because native receive failed before an edit was possible. | `730b7fdbdb0398c45ab29c0b7763aed2fef638857cf095742c68b5083dc154d3` |
| unknown-new-to-old / V1 single | BASELINE_UNSUPPORTED; REMOTE_PRESENT / SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED / old edit UNTESTED because native receive failed before an edit was possible. | `40f7ca334bdd142685c7c23d9ba7ff56f22942320edba0a1eb802eeee68343a7` |
| unknown-new-to-old / V2 batch | NATIVE_SYNC_COMPLETED; REMOTE_PRESENT / SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED / old edit UNTESTED because native receive failed before an edit was possible. | `0434639885b1f0a76f0e598f76785468920aee6154ad424a2123de1486d9cee3` |

The V2 old-to-new opaque history export has SHA-256 `3e340632877787d27d61b37d3bf880ebd9c09463ae515142ad4712abd28d947a`. Its complete_export is true, entry_unavailable is true, conflicts count is zero and the five-field record exactly matches the immutable source, including raw whitespace and payload hash. This is recoverable history evidence with no active unknown row.

Three old-origin cold receipts retain memories_unchanged=true. All three reclaim nine completed outbox rows; V2 also reclaims nine inbox rows. Final oracle safeguards and their negative controls passed. Captures retain per-table counts/hashes. Full before/after databases and independent /pull response bodies were not persisted, so the full in-run cold/partial-effect comparisons cannot be reconstructed solely from these receipts. The source performs those comparisons before returning. This limits offline evidence scope.

The artifact-only manifest correction now includes two source-level old-origin refusals for each of three modes. Independent comparison verified six summary attempts against raw receipts, all nine raw receipt hashes unchanged and every other case unchanged. Only three old-origin summary fields changed. The transition is retained in `407-handoff-ae6144f.summary-correction.json`. New-to-old old-edit coverage remains UNTESTED after receive refusal.

Earlier strict-failure logs remain `407-final-unknown-old-to-new.log` SHA-256 `847b884f17c75b7b19b025949e943957e648492d6a701e5d91262bd324f56fdc` and `407-final-unknown-new-to-old.log` SHA-256 `9e9868502e10c5fd42bec9cb230bf3005d24d34bc22a26410e755cfb7733aef1`. Earlier same-account service and invalid-known-fixture captures remain separate from final outcomes.

## Main factual updates received during draft audit

- Main reports normal CI52320116594 at ebd3610 has all required jobs SUCCESS. Compiled Windows/Linux SUCCESS and macOS CANCELLED because no host runner/capacity. This is the later status update from main, distinct from the historical empty-artifact snapshot. No new GitHub API check was made here.
- Main reports Rust panic guard416 PASS and repository verification94 pass/one skip. Their exact source/log attribution must remain attached when the official ledger is persisted.
- Main's5ea five-library run is846 pass and11 ignored. Independently parsed package totals are App301, Commands299, Crypto8, Protocol13 and Storage225. Six additional one-test runs in the same log are separate probes. Log `E:/respire-preview-targets/candidate/cargo-2026-12-28T15-25-04-537Z.log` has SHA-256 `05a3bce98008e7ed62b73c70b1b2bba7bfd2e3551c81f95fbd849240c86ffbd3`. Earlier1067186 run remains separately recorded at844.
- Native helper attribution is resolved by direct comparison of all three raw identity records in `E:/respire-preview-targets/candidate/privacy-9cbc-native.log`. Retained log SHA-256 is `eb8834afdaaf2302ca5136ecd8d3308a6f3ea7b4506288dcb035cfe984b684f6`. The scan409-06 invoking log has no Runtime hash line, so its immutable binary pin remains unresolved. No overwritten executable establishes historical identity.
- #411 required per-OS behavior follows canonical acceptance exactly, stop conversion, preserve upgraded edits, restore a copy and demonstrate unsupported-field hold. Additional native publication-boundary tests retain their recorded scope and introduce no new all-OS gate.

## Compatibility-cell draft

The metadata availability snapshot was taken on December 28 around 14:20 UTC in the earlier read-only API audit. API 200 describes an asset metadata record. No asset download or execution occurred in that audit. Asset identities and historical SHA-256 digests remain in support-roster.md and legacy-releases.csv. The owner has not confirmed a support floor, so the full reviewed observed roster remains in scope. This table preserves family anchors and outstanding cells, with the source documents retaining the complete OS/architecture/package inventory.

| Family/version/platform | Source SHA | Artifact identity / availability snapshot | Last retained actual evidence | Missing action |
| --- | --- | --- | --- | --- |
| Earliest npm0.1.0 Linux x64 | a3d77f092852d127f53610cd0bf82fcd12b9cdf6 | npm launcher and payload integrity recorded | QEMU synthetic-peer retry/rejection/tombstone and independent decrypt | Unchanged-server service before/after candidate; identify libc. |
| 1memory0.2.1 Windows x64 | 9878e22672374c6ef9b2bfa2d87919e32d23847d | 548204236, API200 | Release identity | Native isolated old-only and candidate-adjacent service. |
| 1memory0.2.42 Windows x64 | a20f4df3e57c13f248e4d64bb1c259e74aeafd1a | 574677842, API200 | Release identity, V1-only family source | Actual service cell. |
| 1memory0.2.43 Windows x64 | c49ce8f5bd76a3d03b83871b6439328002bb6239 | 574925243, API200 | Release identity, negotiated V2 source | Actual service across supported fallback modes. |
| 1memory0.2.44 Windows x64 | c046b3d2be00313898b5e32cad53665c96867c71 | 575072407, API200 | Release identity, conflict-capable source | Actual service/recovery cell. |
| Predecessor desktop1.0.0 Windows setup | UNRESOLVED actual build source | 581799698, API200 | Release metadata | Resolve actual source/build provenance and native desktop cell. |
| Predecessor1.0.1 Windows raw | UNRESOLVED actual build source | 582645123, API200 | Release metadata | Mirror bot tags do not establish actual build source. |
| Predecessor1.0.6-dev.16 Windows raw | UNRESOLVED actual build source | 591881562, API200 | Release metadata | Resolve source and run family service. |
| MonolithicCLI1.0.6-dev.37036634228 Windows x64 | ea5015df651dd0bcc225b6176f2d343e061b4479 | 606071903, API200 | Local V1/V2/V3 reads, history edits, old-only three routes in monolithic cohort | Mixed rich and candidate-adjacent before/after. |
| MonolithicCLI1.0.7 Windows x64 | 3cd7e8e3a456ae9131deb0f345552a6e178f8fe1 | 606982303, API200 | Monolithic cohort local/history/old-only evidence | Mixed rich and wider platform. |
| MonolithicCLI exact1.0.10 | 08e57d648248f7d79f9d711bd4315471be2c39c7 tag | Exact release404 | Source tag only | Missing required artifact identity. Keep dev.4 as separately named cell. |
| MonolithicCLI1.0.10-dev.4 Windows x64 | Not independently resolved in this draft | 612828450, API200 | Monolithic cohort local/history/old-only evidence | Source/build identity and mixed/wider-platform cell. |
| CLI1.0.21-dev.4 Windows x64 | decfe512f5f59f2bfa96ab0df358d72ad92e9e55 | 707425535, API200 | App dependency anchor | Actual paired host/runtime service. |
| SplitCLI1.0.21-dev.6 +Runtime dev.17 Windows x64 | 425f397db2a64347d3d27fa93db630fad6b9b520 / 1d8a1bda4b6c43ec4df0dad8f4578908e13ba322 | 721165956 /720332078, API200 | Eight CLI/eight RPC vector reads, V4 attach, history writes | Actual selected-runtime service and before/after candidate. |
| Split2.x CLIdev.3 +Runtime dev.1 Windows x64 | 2d105ec0e400d176923e859e189e9c805bcc4f04 / f33fc4e80ea0abea2d0bce1f9ee80755d70beada | 743362484 /724576348, API200 | Pinned artifact/source identities | Paired entrypoint service. |
| MonorepoRuntime2.0.4 Windows x64 | d85477763d5387427cae6470f7fb70d9dc8e07ea | 941964616, API200 | Eight-vector reads, unlock controls, history, old-only three routes | Full mixed/platform cells. |
| MonorepoRuntime2.0.5-dev.1 Windows x64 | 67d1dac36606546f55dbfd42adc0036266a7c6ed | 953339346, API200 | Eight-vector reads, unlock controls, history, old-only three routes | Full mixed/platform cells. |
| Client2 v0.1.0 six platforms | 347a2514a9bc60235dc57db1879d869474b5142e | 687613321 is Windows anchor, API200 | Package inventory | Actual historical host plus selected Runtime per reviewed platform. |
| Client2 v2.0.0-dev.3 | c5f2687e2e0459063e293250d00c0c1a52d3581f | 733947730 Windows anchor, API200; five raw targets observed | Package inventory | Actual host/runtime. Missing MacIntel in this specific release remains explicit. |
| macOSIntelCLI1.0.20-dev.14 +Runtime1.0.21-dev.2 | 3c41a0f761055b005a780abddbda64ee6fefc5bd / b4edc06a966028fab4afe5a240659fae04ff05ce | 702309777 /711784355, API200 | Metadata package anchors | Native runner actual execution. |
| npm0.1.2 /0.2.0 /1.0.6-dev.37034009625 | See roster/feed inventory | Required observed versions retained | Inventory evidence only in this draft | Resolve exact integrity/source and run required cells. No support-floor waiver. |
| Other reviewed OS/arch/package-format cells | See support-roster.md and legacy-releases.csv | LinuxGNU x64/ARM64, historicalmusl, WinARM64, macOSARM64/Intel, installers/archives/raw/aliases | SelectedWindows receipts cover only their named cells | Native runner plus exact installed artifact/selected Runtime; retain all reviewed roster cells. |
| Packaged Preview candidate | Final package source/hash pending reconciliation | Current packaging inventory, no final package receipt in this draft | Development binaries/test executables above | Exact package downloads/install/recovery and affected final-head qualification. |

## CI packaging and deployment blockers

- Last API CI snapshot retained here was ebd3610f4e40b6129921cb492741539853e8d89a around December 28 15:05 UTC. CI52320116594 was in progress and compiled E2E52320026005 queued, with empty artifact lists then. These are historical observations and require fresh metadata reconciliation by main.
- Reviewed packaging definitions cover six native Runtime targets, eight CLI targets including musl and six Client2 targets. Payload upload conditions require qualifying push or manual-main execution. A Preview PR job alone does not establish package availability. Recorded retention is Runtime payload three days, CLI/Client2 two days and evidence seven days.
- Current Runtime musl omission follows the reviewed ONNX source-closure404 limitation. Historical musl cells remain in the support roster.
- Historical server run40853182734 formerly held artifact12888556030. The API artifact list was empty after expiration. Source fb370b2a49193db64d2530c9af9a2a3895fd231c and a differently built image cannot establish actual deployed identity/configuration.
- #363 requires sanitized operator evidence for API revision, immutable image/package identity and effective DB/schema/auth/ingress configuration, plus support-floor confirmation. This task has no production-access authorization.

## Affected-head replay and next review actions

1. Persist the independently reviewed ae6144f six-case receipts and source fingerprint. Preserve their exact author-binary attribution, routing, refusal and cold-reclamation scope. The bounded receipt review above is complete. Broader qualification gaps retain HOLD.
2. Map changes after each receipt to affected acceptance paths. Replay reset/concurrency, raw migration/Golden, publication/recovery and CLI/native entry points where changed. Keep exact executable selection from build metadata. Old full-suite counts retain old-head scope.
3. Reconcile final #410 matched-host budgets, ignored resource tests and final artifact builds. Canonical-capture microbenchmarks and development-binary tests have their own scope.
4. Run available Windows historical family/selected-runtime service cells on isolated accounts/profiles. Complete native non-Windows cells using their platform runners and real artifacts. Preserve same-account post-rich failure separately from fresh-account controls.
5. Independently audit each remaining task receipt against its canonical linked acceptance and update issue/Project status through main. Three recorded accepted tasks plus 48 unreconciled/HOLD tasks are represented here.
6. Keep #412 HOLD until all required cells and 51-task evidence reconcile. #363 deployment HOLD remains compatible with separately governed incremental Preview integration. Final milestone completion and release recommendation retain their acceptance dependencies.

## Latest integration update

Main integrated the reviewed #407 fixtures as62058612e3c84d9304d67e079b0beb5efe620dca and6b5664e92b504fa2cb6e6d0b3583cdfb49439a50. Main reports its13-native-case replay will follow48 resource cases. Main also reports owned server44740 stopped and joined with exit0 after Dalton handoff. These updates establish no new execution PASS. No server or process was contacted by this reviewer.

## Draft provenance and limitations

This draft was written in an isolated audit412-draft worktree from candidate5ea8893. It changes this Markdown file only. It uses current source/ledger reads, git-object hashing and retained earlier API/source/log observations. No build, live profile, server request, artifact download, scanner rerun or external post occurred. Nine offline #407 oracle controls were executed during the subsequent receipt review. API availability was not refreshed. The 51 task entries are a reconciliation inventory with explicit gaps. Main persisted this inventory after checking task coverage, scope, receipt attribution and the corrections recorded here. Overall acceptance remains HOLD.

## Independent interruption replay and current recovery defect

Pauli independently replayed Storage interruption, complete schema/typed-value
rollback, queue retention, verified backups, retry and two cold processes, plus
App cancellation after child commit and successful retry. Five completed native
selections and one owned child termination took 1.719 seconds. Retained receipt
E:/respire-preview-targets/p412-independent-20261228/evidence/receipt.json has SHA-256
0b08b70fe57d6642fcf11ddaee5c5c3586179eae8a27b756b6d22e36f0d49d17.
App stdout and full SQL manifests remain. The existing Storage observer asserted
exit0 and one executed test but consumed its raw child stdout. App artifact is
clean ebd3610. Storage artifact is hash-pinned but its exact build commit is
independently unestablished. Native fixture scope remains separate from packages.

Actual normal Runtime process interruption preserved original SQLite data, but
replacement Runtime exited2 before HTTP with Preview migration is pending.
Diagnostic is E:/respire-preview-targets/psyncadmission/p411packaged/dev-diagnostic.json.
Runtime source fc35263 has SHA-256
5e4d3fddf53718c220fccd7b4c1dc3d59fa88c7cc264a6cddc75c939c548051d.
The existing LockedLegacy recovery path is not reached through startup identity.
The correction and Windows actual-process replay are recorded below. Final
combined-head and package/platform acceptance keep #411/#412 HOLD.

## Main affected replay after fixture integration

At 6b5664e main explicitly ran all 13 rich fixture tests with zero skips,
including four actual historical/Preview conversion and cold-read cases.
Retained log is E:/respire-preview-targets/candidate/rich407-6b5664e.log.
Three frozen native oracle cases passed, followed by independent stock-SQLite
comparison of four heads, two pending versions, eight links and 24 original
tables. All 17 deliberate corruptions failed and the clean control recovered.
Retained log is E:/respire-preview-targets/candidate/frozen-6b5664e.log.
These scoped checks retain the overall compatibility and deployment HOLDs.

## Current Windows compiled failure

Normal CI52327057578 at dd70868 passed. Compiled run52327057628 failed its
Windows beta-space write in E2E-005 and passed Linux. Main rebuilt Runtime from
6b5664e, digest prefix4f09c0f7, and replayed all E2E-005 steps on three fresh
profiles successfully. The original CI failure remains unresolved. Commit
d6664e4 moves sanitized expected/received status diagnostics into the shared
runner and removes the extra request listener. All 24 runner tests pass after
two fail-first regressions, with independent review. A full Windows compiled
rerun and diagnosis remain required. The diagnostic refactor claims no bug fix.

For #409, data-only backup evidence covers snapshot privacy. Its HOLD depends
on deployed equivalence, artifact identity and remaining final-source replay.

## Integrated recovery and simplicity corrections

Root recovery fixes a1a610e and 1cff468 are integrated as 11d4fd8 and 581c63e.
A fresh independent source/manifest review passed the exact changes. Ordinary
pending-library business admission remains blocked. Explicit recovery verifies
the staged original and all typed tables before recovering the live SQLite journal.
The independent Windows development replay completed in 15.226 seconds,
with all four owned processes joined. Source 1cff468e03bf66de5f5b63025c442f09dab336bd and Runtime
hash f21b2dfe4be1754d79b5951734e26b2693e8790026b1557f809089971272630a remain the replay's exact scope.
Receipt SHA-256 is df3d2b88bfc4c3a869c6f6cbf4ba1132dd48e58f9e72de5be85d6b8f29d32a54.

The separate Windows private-package replay at a83ef51 passed with all 16
payload files verified. Its producer records debug profile and null workflow
provenance. Linux/macOS execution and final candidate package acceptance remain
open. CI now privately stages actual native archives and uploads recovery evidence.
No release was published.

The retained-parent and target-manifest reductions preserve full validation.
The proposed discarded-manifest removal was withdrawn after a real last-member
corruption control showed that it could permit earlier conversion. Original
all-member preflight ordering remains, protected by a regression. The paired
shared-host debug experiment observed 64.0795 versus 60.5554 seconds median for
100 distinct one-MiB records, with 34 targeted passes and two separate ignored
handles. Its scope is recorded in p410lean-evidence/preserved-verification.json.

Fixture consolidation integrated d25ff2a, 80a2940 and f8e6f03, net 86 lines removed.
Canonical generation guard and bounded ordinary openers are integrated at 42e7c96.
Both the unavailable-temp control and copied-receipt/legacy-header control failed
before their respective fixes. All five local-scope cases pass afterward. Python
handoff expectations at 43d1bc3 retain locked recovery and refused business reads.
Main combined libraries at 7b4bdda passed 853 tests with zero failures and 11
separately gated ignores. Frozen native conversion passed three cases, with
independent stock-SQLite parity and 17 rejected corruption controls.

The final-source Windows private debug package passed actual recovery in 15.522
seconds, verifying all 16 payload files and joining four owned processes.
Receipt is candidate/package-7b4bdda/recovery.json with its identity, full-manifest
and producer-provenance sidecars. Runtime digest prefix is dd50b8c8, CLI 56526b20.
The fresh Golden suite passed all nine cases without skips. Fixture consolidation
passed 13 final Windows entries, with all 52 direct children closed. An initial
serving-identity attempt used the release asset basename and failed process-name
recognition. Its retained failure was followed by a byte-identical canonical-name
copy beside verified sidecars. This is Windows execution-layout evidence.

Five-boundary handoff initially failed because a prior joined locked probe left
its endpoint. Independently reviewed 0b89563 retires only that verified probe
publication. Nonzero corrupted-claim exit and absent-endpoint assertions remain.
All five boundaries then passed in 53.172 seconds with 32 owned processes joined.
Receipt candidate/handoff-0b89563/receipt.json records both executable hashes.
Its appSourceCommit field records the harness checkout, not compilation identity.
Both binaries were built at clean 7b4bdda and only the Python harness changed.

Normal CI52350375539 passed at 17c77f6. Its compiled Linux failure was traced to copied Runtime images missing adjacent
resources. Reviewed 5bd9262 reuses the verified package. Run52369505328 at PR head2ec6be4 now passes compiled Linux
x64/ARM64 and Windows x64. Windows ARM64 also passes; macOS Intel is pending. macOS ARM64 cancelled without a runner; a job retry
must wait for the enclosing run to finish. These observations retain their named-job scope.

Normal run52369505122 passes all required jobs and ci-gate. Linux ARM64 Runtime job161981972453 passes both
genuine fail-first controls, restores source bytes, then passes eight admission and three portable cases. Its full Storage
suite passes243 with eight gated ignores. Linux x64 also passes. GitHub executes merge checkout b40cefdd, whose parents are
Preview5893ae5 and PR head2ec6be4. The earlier cancelled job retains its own separate scope.

Combined libraries at1d31514 passed877, zero failures and11 gated ignores. The only delta to2ec6be4 is an inner test-only
attribute. Its foreground case, 431-file panic guard and 1,173-source line ratchet pass. Repository verification at1d31514
passes94 with one platform skip. Broad workspace rustfmt previously reported formatting differences. Windows package2ec6be4
recovery passes16 verified files and four joined children. Fresh Golden9, frozen3, stock-SQLite17 rejection controls and
five publication boundaries pass; all32 handoff process entries joined. Bacon independently reviewed these receipts. Native
App interruption and packaged Runtime phases retain their distinct execution scopes.

Final scan409-2ec6be4-01 completes three transports against unchanged fb370b2: 453 markers, six sinks, zero hits/errors,
3,969 rows over20 tables and3,697 history rows. All six exposed controls reject; telemetry sends one enabled POST and zero
opted-out POSTs. Five binary roles,16 sources and16 package files match before and after. The107-file receipt hash
is805afa5e05bf47436224fccbd4fd671130f97ef0bc14947db52b8016d41ad1aa. All owned services and children are closed. Hegel passes typed SELECT/COPY multiset, custody and six-control replay review. Backup evidence remains data-only. Historical949-03 identity assertions require reconciliation against the retained invocation, closure and manifest.

Default-off old receivers still refuse rich metadata; their memories remain empty. Separately, configured same-account
receivers complete all six cells, each0-to9 exact originals, using harness21d823d and frozen Runtime2ec6be4. Hegel
reviewed136 sealed files and all54 received routing/ciphertext/nonce tuples. These are configured empty-library first
receives. Populated libraries, rich API rewrites, diary/tombstones and unknown recovery retain their gates.

Resource replay13fde56 passes48 cases,63 verified backups,96 cold opens and18 interruptions, zero breaches. Max13.4202417s,
RSS34,803,712B, disk634,948,568B. Observations p395/evidence-_3jlmigp/observations.jsonl hash is
0c6ec3172e33cf08b0744ee66c6a897a5f70a30e08dcb7bad0f7a0a9d25f610f. Final write/status/queue/telemetry budgets remain
separately under replay. Source-reviewed c5a730d and2f749ff test-gate the rollback facade and remove the unused model
constructor wrapper, net six lines removed; four focused checks pass. Windows Runtime/package dace1c6 and Golden9 also pass
after these changes. Source-reviewed dace1c6 adds CJK fonts to the existing Linux CI dependency step. Artifact18080933876
retains82 paired screenshots,41 per language. Actual Client2 CI passes, but Chinese body/control glyphs are missing.
Readable new screenshots remain required. Overall lean acceptance remains pending full review.

Original receipt parity passes full App edited/purged upgrade and restart without a production bypass. All25 old inline
threads have individual fix/refutation dispositions, including the baseline minted-ID import contract. Exact-head robot
review is pending. The earlier17c77f6 REJECT and incomplete coverage are retained. Overall lean, compatibility, performance,
deployment and final gates remain HOLD.
