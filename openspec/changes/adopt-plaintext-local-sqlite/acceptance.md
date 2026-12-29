# Evidence and release gates

## Review boundary

A plan PASS validates documents, dependency coverage and tracker parity only. V2 authorizes Preview implementation. Retain only independently accepted results. No review, issue state or milestone grants rollout permission. #412 records a release recommendation for a tested candidate only.

## Per-issue audit

Use [Project 5](https://github.com/orgs/risense-ai/projects/5) for status and the issue for evidence. After authorization, require PASS on every direct prerequisite in [tasks.md](tasks.md). The Requires list is authoritative in both the plan and issue body. A missing dependency, cycle or uncovered phase task fails plan review. A failed case stays open. Rerun affected evidence after a change to the tested head. Each milestone ends with an independent read-only replay by someone other than the implementer. A documentation task may use source links, strict validation and scenario tracing. Product behavior requires running code.

| Evidence | Required record |
| --- | --- |
| Identity | Task, baseline, exact tested commit, PR or reviewable diff, owner, reviewer, date and environment |
| Reproduction | Commands, fixture or binary hashes, protocol and platform, inputs and failure injection point |
| Result | Expected and observed output, assertion counts and redacted artifact links, PASS, FAIL or UNTESTED |
| Design review | Shared path, adjacent callers, retired code, dependency or fallback justification and performance deltas |
| Recovery | Last safe state, reversal command or procedure, preserved pending work and verified retry |
| Decision | Independent verdict and unresolved cases. FAIL or required UNTESTED holds the issue and all dependent gates |

Record only synthetic data in public evidence. Use isolated RSRS_DATA_DIR, homes, credential stores and ports. Never use a live library, production secrets or a production write endpoint.

## Lean-change review

For the exact diff identify the one authoritative owner and the path it replaces. Compare the smallest reuse option with any new column, counter, wrapper, state machine, retry loop, worker or fallback. Require a failing case for additional machinery. Validate external input at its owning boundary and reuse verified values internally. Keep mandatory identity rechecks at asynchronous boundaries. Trace one representative operation and count database passes, full-body copies and codec calls. Reject repeated validation of the same invariant without a changed trust boundary, redundant parsing, unused helpers, a new unbounded scan or a patch over an obsolete branch.

Remove superseded candidate logic with its replacement. A temporary adapter needs a named removal task and an observable exit condition. #410 verifies zero temporary paths left. Preserve shipped migrations, wire readers and recovery paths tied to an actual supported fixture. Documentation and evidence tasks audit duplication and assumptions in their own scope. Apply the specific audit in each issue. A generic checklist alone cannot pass.

## Requirement traceability

| Requirement | Runtime owner and implementation | Test and independent decision |
| --- | --- | --- |
| LOC-1 Structured authority | [storage/src/transport/local.rs](../../../apps/runtime/crates/storage/src/transport/local.rs) - #367 and #371 | #366 field oracle, #374 CRUD and stock SQLite |
| LOC-2 Independent readiness | [app/src/service/session_access.rs](../../../apps/runtime/crates/app/src/service/session_access.rs) - #374 and #397 | #397 real CLI, MCP, GUI, access and switch cases |
| LOC-3 Portable access | [app/src/snapshot/backup_archive.rs](../../../apps/runtime/crates/app/src/snapshot/backup_archive.rs) - #367, #374 | #397 read-only WAL reader and isolated offline restore |
| LOC-4 Scoped performance | [storage/src/transport/local/scoped_metadata.rs](../../../apps/runtime/crates/storage/src/transport/local/scoped_metadata.rs) - #361, #371 and #373 | #374 and #410 query plans, polling and telemetry |
| SYN-1 Durable versions | [storage/src/transport/local/sync.rs](../../../apps/runtime/crates/storage/src/transport/local/sync.rs) - #375 and #378 | #378 ordering, crash and delayed receipts |
| SYN-2 Ciphertext egress | [app/src/transport/remote.rs](../../../apps/runtime/crates/app/src/transport/remote.rs) - #381 and #387 | #387 contract review and #406 server-side canaries |
| SYN-3 Inbound recovery | [app/src/sync.rs](../../../apps/runtime/crates/app/src/sync.rs) - #381 and #378 | #387 and #406 replay, conflict and restore |
| SYN-4 Mixed writers | [app/src/transport/remote.rs](../../../apps/runtime/crates/app/src/transport/remote.rs) - #363, #406 | #406 convergence and #412 release decision |
| MIG-1 Verified admission | [storage/src/transport/local/startup_schema.rs](../../../apps/runtime/crates/storage/src/transport/local/startup_schema.rs) - #388 | #395 and #397 original preservation |
| MIG-2 Transactional parity | [storage/src/transport/local/schema.rs](../../../apps/runtime/crates/storage/src/transport/local/schema.rs) - #391 | #395 and #397 manifests and retry |
| MIG-3 Recovery and release | [storage/src/transport/local/migration_backup.rs](../../../apps/runtime/crates/storage/src/transport/local/migration_backup.rs) - #395, #412 | #397 native restore and #412 independent hold or go |

#361 owns the rules, inventory and budgets. #366 owns the oracle and baseline audit. Use [tasks.md](tasks.md) for the complete dependency graph.

## Compatibility matrix

Pin legacy binaries and test environment at M20. Pin the candidate hash when available. Include each supported historical release family, the oldest supported V1 client, #359 and the candidate. Use the deployed server build and configuration in an isolated environment. Record exact client and server build IDs for every cell. V1-only fixtures supplement the unchanged deployment test. Never force a previously negotiated V2 space down to V1.

| Writer → reader → next writer | Required observation |
| --- | --- |
| Old → old → old before and after candidate traffic | Existing login, fetch, edit, delete and incremental service continue |
| Old → new → old | Existing ciphertext decodes, candidate stores complete plaintext and old binary reads the next edit |
| New → old → new | Real old binary edits and reparents. Compare raw kinds, unrelated metadata, nested unknown fields and ordered links after re-seal |
| New → new with independent profiles | Concurrent offline edits, deletion, restore, conflict, duplicate pages and late receipts converge or expose recoverable conflict |
| Local-only → explicitly bound → signed out | First pull reconciles existing data. No unbound upload or cross-space write. Local use survives logout |

For each supported cell include Vault and envelope variants the original writer can produce, a diary entry, a long Unicode body, an empty tombstone and a deleted record with history. Verify V1 batch and single fallback, V2 paged pull and push, conflict resolution and restore. Preserve byte-for-byte retry envelopes. Separate the old-only service verdict from the old-writer round-trip verdict. Record #363 baseline limitations. For every edit require exact unrelated fields or a visible conflict retaining the complete original before loss. Silent loss always blocks release. No new endpoint, required header, cipher suite, cloud migration or blanket reupload.

Include the first V2 negotiation with a legacy-confirmed parent and pending child, an ordinary V2 restart without requeue and an explicit snapshot reset followed by a stale receipt. Compare original lineage, replacement ancestry and final effects. Test purge separately from soft delete on both fresh and converted rows, with and without a legacy encrypted tuple. Test manual, remote-empty and due versus non-due cases. Check body and derivative clearing, restore 404 after purge, witness classification, no echo and preserved required evidence.

## Privacy and performance

Use a unique synthetic marker per business field. Inspect decoded bodies after decompression, retry queues crossing the network, error reports, server persistence, history, logs and backup snapshots. Check a strict wire allowlist and decrypt captured ciphertext independently on a test client to prove it contains the intended data. A deliberately exposed marker must fail the scanner. Require zero leaks. Missing access to server-side evidence is UNTESTED.

Use the same machine, model, fixture and warmup for #359 and candidate. At 1k and 100k rows, record five runs of 100 scoped writes, p50 and p95, row visits and query plans. For each size and percentile the candidate median across runs must be at most the slowest of the five corresponding #359 runs. Freeze raw timings, fixture hashes, hardware and warmup at #361. Record row visits per scoped query and reject growth beyond the corresponding baseline maximum unless an independently reviewed, indexed query plan demonstrates a fixed additional lookup. No threshold changes after candidate measurements. Require no new library-wide scan on a scoped write, zero additional per-poll filesystem probes attributable to a warm unchanged light snapshot, measured against an identical live authority-only control, correct invalidation on scope changes and redacted 503 operation telemetry. Preserve the historical whole-request zero-I/O diagnostic and its observed red result separately. The #361 baseline decision excludes mandatory live authorization I/O from the snapshot budget. Verify instance switch invalidates old counters, duplicate deltas are counted once and opt-out emits no telemetry. Use two isolated queue cohorts. For offline growth use 100 successive 1 MiB bodies while unbound and while bound offline. Unbound edits create zero cloud operations. A sealed hex-encoded 1 MiB body exceeds the existing 1 MiB batch ceiling. Verify visible oversize error, zero sends for that operation, no false receipt and exact pending retention on restart. Test the adapter directly with a synthetic outbox version if an earlier input limit applies. Never use this cohort to require successful acknowledgement.

For send and cleanup use a separate queue of 100 edits with 64 KiB ASCII bodies. Check actual encoded size plus framing against the smaller of negotiated and existing limits. Reduce the sendable body size and record the measured value if required. Exercise receipt handling with controlled valid inputs at M22, actual sealed batches and acknowledgement later in M22 and packaged replay at M26. Record retained history count, peak and post-cleanup bytes. Require zero unreferenced live queue copies after eligible cleanup. Measure live rows separately from reusable SQLite pages. For the [migration matrix](migration.md), freeze numeric per-platform resource limits in #361 for queue bytes, peak memory, extra disk and elapsed time using measured baseline sizes and documented target capacity. A missing numeric budget blocks #366. A measured breach blocks the affected gate. Never drop historical obligations to hit a size target.

## Reproduction entry points

Run applicable commands from the repository root. Follow test-cases/fixtures/db/README.md for compiled upgrade and populated probes and test-cases/README.md for native E2E. The frozen schema test covers only its historical fixture.

~~~sh
openspec validate adopt-plaintext-local-sqlite --strict --no-interactive
node --test test-cases/fixtures/db/schema-fixture.test.mjs
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_crypto golden_vaults_domains_auth_and_ciphertexts
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage
node apps/runtime/scripts/test-v1-route-parity.mjs
node scripts/check-core-dependencies.mjs
node scripts/check-guardrails.mjs
make check
git diff --check
~~~

For each changed UI interaction register a dedicated Playwright case in apps/client2/scripts/run-frontend-ci.mjs with en and zh screenshots. Exercise cross-component changes through real binaries on isolated profiles. Rehearse failure points from [migration.md](migration.md) on supported platforms. Capture actual command output and identify skipped tests explicitly.

## Phase boundaries

The milestone audit (#366, #447, #374, #387, #397 or #412) reviews all transitive inputs in that phase. Require a fresh independent reproduction of the named cases and PASS evidence for every task in scope. Carry the exact fixture, platform and head identities forward. A change invalidates affected evidence and dependent verdicts. #387 qualifies isolated transport using the unchanged server. #406 requires actual packaged clients and server-side evidence. #374 verifies the contract and generated consumers before interface-specific checks. Keep coordinated product changes together through #397. Early review of a component does not authorize publishing a partial migration.

## Activation

Use development fixtures first, then packaged disposable pilots on each supported OS. Pause on any unexplained parity difference, leaked content, unavailable legacy service, lost operation, unverified rollback or missing gate evidence. Preserve both generations and suspend affected sync. The release owner records the hold or go decision and reviewer in #412. A GO recommendation still requires a separate release decision. Monitor redacted migration outcome counts, retry failures and compatibility errors without collecting content.
