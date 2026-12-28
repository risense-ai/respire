# Preview qualification ledger

Updated 2026-12-28 UTC. Original GOAL deadline is 2026-12-29 03:38:05 UTC.
Issue acceptance follows acceptance.md. Draft receipts do not close prerequisite
or package gates. Only #361, #362 and #365 are formally accepted so far.

## Branch and execution boundary

- Main baseline is 67d1dac, including #359 at 410c3cc.
- Remote Preview remains at 5893ae5 with baseline and planning evidence.
- Combined work uses task/candidate. Every submitted commit is pushed to
  task/plaintext-preview-qualification through PR #414, whose base is Preview.
- Per-issue work and independent reviews use isolated worktrees. No merge into
  main or Develop, release publication or production migration is authorized.
- Runtime and database tests use synthetic profiles and owned loopback services.
- Current workers use GPT-6.1 Sol with Medium effort. Earlier receipts retain
  their original authorship and scope.

## Required PR review

PR #414 is ready for review. The latest observed asura-reviewer acknowledgement
is in progress on dd70868. This does not approve later heads. Preview is included
in incremental bot review and in pull-request CI and compiled E2E triggers.
Merge requires exact-head bot PASS, passing ci-gate and resolved review threads.
The existing pr-merge-ready.mjs checks those conditions before integration.
No product change has been integrated into Preview yet.

## Milestone evidence

| Milestone | Observed draft evidence | Remaining qualification |
| --- | --- | --- |
| M20 | #361 architecture, #362 field/wire inventory and #365 frozen budgets accepted. Historic #359 clients and disconnected Linux V1 writer exercised. | #363 deployed artifact and effective configuration unknown. #364 and #366 baseline acceptance remains conditional. |
| M21 | Structured CRUD, import links, lifecycle, witness, keyless recall and raw nested preservation exercised. | Final combined-head #374 independent acceptance and supported-platform replay. |
| M22 | Ordered versions, delayed receipts, epochs, conflict decisions and restoration exercised. Independent #380 audit passed its scoped checks. | Complete prerequisite gate and final-head replay. |
| M23 | Three old/new transport modes against pinned fb370b2 and focused egress cases passed. | Final rich-field capture, package/platform matrix and deployment qualification. |
| M24 | Frozen conversion oracle and 48-case Windows recovery rehearsal passed their recorded scopes. | Exact final-head recovery, multi-store admission and platform qualification. |
| M25 | Actual CLI/MCP, native identity, explicit migration, keyless model switching and snapshot drafts exercised. | Integrated CLI creation/snapshot replay, UI/runtime and native platform gates. |
| M26 | Old/new recovery and basic six-sink privacy capture passed their recorded scopes. | Full-field capture, final resource caps, independent #411 audit and #412 recommendation. |

## Combined local suites

The five-package Windows Rust library run at 1067186 passed 844 tests with zero
failures. App passed 301, Commands 299, Storage 223, Crypto 8 and Protocol 13.
One App rehearsal, one Commands benchmark and seven Storage fixture/resource
cases were ignored and require explicit execution. The retained raw log is
E:/respire-preview-targets/candidate/full-five-1067186.log.
Repository verification passed 94 with one platform skip. The native panic
guard passed all 408 changed Rust files at that exact head.

After the two-file optimization in 7ad4498, Storage also passed 223 with seven
ignored and both nested-preservation regressions passed with none ignored.
A fresh reviewer inspected the exact source blobs and retained logs and found
no P0/P1/P2 in that delta. It did not independently execute native binaries.

## Current native CI checkpoint

Automatic CI and compiled E2E ran on 9cbc7d0. CLI, Client2, contracts,
docs/fixtures and installer passed. The panic guard found six test-helper sites
whose files lacked explicit file-level test scope. Commit 1067186 integrates
36d74c7, adding only valid file-local cfg(test) attributes. The unchanged native
guard then passed 408 files. Fresh independent source review passed this delta.
Several earlier Runtime/Core jobs were cancelled and have no passing receipt.

Compiled Linux still exposed the cold-keygen identity transition described below.
The correction is integrated at 33f96a1, with author native receipts and fresh
independent review. Exact-head cross-platform CI remains required after the next
coherent push. Queued, running and cancelled jobs are never counted as passes.

## Native identity, CLI and Client2

Commit a1aace5 integrated the shared native local-owner and credential-readiness
correction. Six actual Windows Runtime/CLI start and restart cases passed for
malformed cloud sessions, legacy V1/V3, migrated anonymous, absent and bound
profiles. Persisted database-name substitution was refused without source
mutation. A fresh source/log review found no scoped P0/P1/P2.

Runtime SHA-256 for that receipt was
e62364365f5daec046801ddf2808dc2c3744c034099941c15602bde9f54b12d9.
Actual CPUExecutionProvider model-switch scenarios passed REST and RPC,
shadow/non-shadow, missing-asset refusal and keyless cold restart on that binary.
The fixture supplied tiny valid local ONNX assets and removed Core test mode.

Commits c08f23d and 5b3bf91 exercise real legacy unlock, explicit conversion,
original onememory.db custody and fresh native scope in Go. Both real-Runtime
unlock tests and 20 migration subcases passed locally. V1 accepts its shipped
store_ready-only receipt. Supplied schema versions remain exact, and null or
wrong values are rejected. Fresh independent source review closed the findings.
Full Go and platform CI qualification remains open.

The actual CLI creation harness reproduced creation_outcome_unknown after a
successful owner/generation transition. Commit c08ab01 integrates the focused
fix from 1c3d53f. The author ran actual CLI/MCP successfully. Main repeated the complete actual
CLI/MCP path on the newer 64ca28a0 Runtime with no failure, including creation,
mutual reads/writes, recall and expected unbound-sync refusal. The log is
E:/respire-preview-targets/candidate/cli-mcp-9cbc.log. Fresh independent
source review found no P0/P1/P2. It retains process, PID, instance, profile and
bearer pins and observes dropped replies once without replay. Cross-platform
replay remains pending. Main ran the actual integrated
snapshot CLI against freshly built binaries and passed WAL snapshot, exact
detached restore, invalid destination/corruption refusals and fresh offline import.
The retained log is E:/respire-preview-targets/candidate/snapshots-c08ab.log.

Commit 33f96a1 integrates f7fc364, correcting cold-keygen completion after the
verified local-owner transition. Admission still checks the original grant.
Completion verifies App's exact operation/session receipt, then the permitted
owner change and all remaining context fences. Author Windows startup-control
passed 5/5 and eight Go unit/native selections passed twice. Fresh independent
source/log review found no P0/P1/P2. Main repeated startup-control with 5/5 passing and all eight Go selections
passing on Runtime SHA-256
8420ad8355cb641f52f07b97427bc28a59b58a631e928755e11dc3cf423a57b2.
Logs are startup-control-1067186.log and go-native-1067186.log under the candidate
target. Cross-platform replay remains pending. No public protocol or shared grant producer changed.

## Selected sync and reset

Commits 04a43f9 and fc9e047 share selected-sync admission, shorten identity-fence
ownership, validate binding/key authority and invalidate the V1 cursor on reset.
Commits 0448227 and 98d1a3c reconcile stale V1 refetch obligations and revalidate
logout for conflict/history operations. Fresh independent source review closed
the original three findings and both P2 follow-ups on the integrated files.

All ten actual Windows scenarios passed using the e6236436 binary. They cover
automatic and manual child upload, captured boundaries, logout, history,
child/parent/wrong-account reset, V1 cursor rollback and missing restored-server
objects. Rejected ciphertext stays intact with zero rejected reupload. No sibling
queue mutation or reset network request was observed. Four Commands inspection
and six Storage reset cases also passed. Final binary/platform replay remains.

## Queue capacity and write budgets

The unchanged sendable queue test failed first at 26,368,467 bytes against its
frozen 25,165,824 cap. Commit 2ad02b4 reuses existing maintenance after successful
V2 uploads and before echo pull. All three resource cohorts passed. Sendable
peak was 13,187,899 bytes with 100 receipts and no eligible queue residue.
Oversized edits retained all 100 operations and visible refusal. Unbound edits
created no cloud operations. Three ordinary recovery and 15 App sync cases passed.
Fresh source/log review found no P0/P1/P2. Final-head refresh remains required.

Raw nested preservation in e9952b2 initially raised bound forget from seven to
nine SQL statements. Commit 7ad4498 removes the whole-record tombstone rewrite
and skips overlays when the codec emits no nested fields. The unchanged
perf365_writes passed all four 1,000/100,000-row bound/unbound cohorts with the
original seven/five-statement budgets and timing caps. A fresh reviewer parsed
all measurements and retained query plans with zero full-scan steps. Logs are
E:/respire-preview-targets/candidate/{perf,storage,nested}-optimization.log.
Metadata-rich capture duplication remains a separate cost under inspection.

The warm snapshot benchmark now uses actual structured local authority without
Vault at faa52a3. Cached snapshot I/O was zero at 1,000 and 100,000 rows.
Authenticated reads matched identical live-authority controls. Revocation,
profile, generation, instance, owner-epoch and sanitized error checks passed.
The accepted budget is zero incremental snapshot I/O over its authority control.
Fresh source/log review passed. Final-head resource replay remains open.

## Lossless migration and raw data

Commit e9952b2 preserves original nested JSON through title, parent, review,
restore and import edits and exact captured-byte sealing in both namespaces.
Both native Commands regressions passed on the integrated optimization delta.
Earlier raw export correction ea53cb1 passed nine unnormalized cases and malformed
controls in a harness with stubbed decryption. That earlier harness alone does
not establish native authentication or packaged compatibility.

The frozen oracle replay after 7ad4498 and a524b32 matched four heads, two ordered pending versions,
eight links and 24 original tables through stock SQLite. Seventeen independent
corruptions were rejected and the clean control restored. Three converter cases
passed explicitly. This scoped replay passed all three explicit converter cases and the unchanged
stock-SQLite comparators. Later affected storage changes need a new replay.

The refreshed #395 Windows rehearsal completed 48 cases, 63 backups and 96 cold
opens, including 18 interruptions, exhaustion, contention, committed WAL, V0/V1,
100,000 rows and 100 one-MiB bodies. Maximum migration time was 14.869 s,
RSS 34,775,040 bytes and extra disk 634,948,568 bytes, within frozen caps.
Evidence is E:/respire-preview-targets/p395/evidence-3pyo9gle/observations.jsonl
with SHA-256 bba880c4acf95d4940826c4fe74a11163a1fe9f02820e2f0cd6885d2954c4f74.
Its optimized test binary was built after 7ad4498 and a524b32, before the typed
Core error correction. Later source changes need their own affected replay.

Golden commit 3eb8ce8 adds populated onememory.db positive conversion, full
backup parity, selected-file retention and keyless restart. The author observed
9/9 Windows cases on the e6236436 binary. Fresh source review passed without
native execution. Main new-binary Golden replay passed all nine cases with zero skips at
Runtime SHA-256 f67292c42299f2b72a1f07714ffab6e4574bfc857ad2054e8ac164acb6b77bc4.
The retained log is E:/respire-preview-targets/candidate/golden-5f01.log.

## Cloud privacy and unsupported historical metadata

Capture scan409-06 passed all three actual #359/Preview transport modes against
the unchanged pinned fb370b2 server. The prior ledger named a Preview Runtime
hash, but a direct immutable invocation-hash receipt is unresolved. Final-artifact
capture replay must establish that identity explicitly. Old-only before/after and both basic
mixed directions passed. Two migrated known-field specimens per mode exchanged
all 45 known leaves with independent decryption and full receiving SQL checks.
The separate unknown specimen preserved its complete original and refused unsafe
writes. These extended delivery participants were both Preview clients. Actual
old-client rich rewrite qualification remains separate and in progress.

All 453 business markers were absent from six exported sinks. Scanner coverage
was 67 nonempty requests, 891 rows over 20 tables, 750 blobs/head/version/resolution
rows, 42 logs, one actual Client2 telemetry POST and an independent 891-row COPY
snapshot. All six separately exposed controls failed for their own sink only.
Telemetry emitted one 511-byte POST and none after opt-out. The backup is data-only
and has no whole-cluster restore receipt. Fresh independent offline review reran
the scanner and all six exposed controls, reconciled the 891 SELECT/COPY row
values and all 20 table counts, and verified retained file hashes. The scanner
still records HOLD for deployment/package and remaining qualification evidence.

Artifacts are E:/respire-preview-targets/candidate/scan409-06 and the separate
scan409-06-controls. Server exports use independent repeatable-read SELECT and
COPY connections, with matching full table counts. Server stderr bytes were
renamed to a supported .log extension after the scanner correctly reported the
.err extension as UNTESTED. No log content or scanner rule was removed.

Earlier scan409-05 remains FAIL. It conflated public envelope and private payload
timestamps. Commit d9f32dc separates them and independently asserts both values.
All business markers and zero-leak checks remain strict. Independent source review
found no production timestamp conflation. No cloud protocol changed.

Commit 9cbc7d0 corrects the unknown-row retryable store-not-ready 503 to static
nonretryable unsupported_metadata 409. The actual production-router regression
passed on main. Native and worker error provenance remains typed, with real
store/decode failures retaining sanitized retryable 503 handling. Fresh independent
source/log review passed the exact 17-file correction.

Commit 01e761e strengthens the privacy helper to require exact 409, unsupported_metadata and
retryable=false for that specimen, records REFUSED_UNSUPPORTED and preserves
original SQL/export assertions. Its fail-first test caught the previous helper
accepting 503. Main explicitly ran all seven offline/native cases with zero skips
on Runtime 64ca28a0, extracted directly from all three identity records in
privacy-9cbc-native.log. A draft attribution was corrected against these raw
records. The scanner invocation identity remains independently unresolved. Fresh independent source review passed both helper files. No general
unknown-field read support is claimed.

## Staged recovery and final reconciliation

Commits e943c51 and 20be160 integrate the #411 rehearsal and its two independent
oracle corrections. The author Windows development-binary chain passed in
12.016 seconds and five existing recovery cases passed. It compares every offline
version, all four new captures, original queue bytes, tombstones, ancestry and
ordered table/view/index/trigger definitions across preserved generations.
Fresh independent source/evidence review closed both oracle findings.

Retained receipt is E:/respire-preview-targets/psyncadmission/receipts/p411/oracle-final/receipt.json.
The named rehearsal owner joined all recorded child processes and observed them
absent. Main repeated the complete chain on the combined 1067186 App/Storage
test executables and the 8420ad83 Runtime in 11.969 seconds. Its retained receipt
is E:/respire-preview-targets/candidate/recovery411-106/receipt.json. Commit 8078778 integrates 9f8deda for all five native App publication boundaries.
The author observed a 30.797-second pass, preserving all 15 store generations,
beta selection, aliases, claims, queues, payloads and receipts. Pending Runtime
admission and corrupted active/inactive claim refusals passed, followed by exact
recovery. Fresh independent source/evidence review found no P0/P1/P2.
Main repeated all five native boundaries and keyless handoff using the clean
ebd3610 App artifact and the 8420ad83 Runtime. The retained receipt is
E:/respire-preview-targets/candidate/handoff411-ebd2/receipt.json. Initial replay
selected an older test executable and correctly failed for a missing seed marker.
The passing replay selected the executable from Cargo JSON compiler artifacts.
Packaged Windows, Linux/macOS and an actual packaged Runtime interrupted during
publication remain UNTESTED. #411 and #412 are
In Progress with acceptance HOLD. The persisted reconciliation inventories all 51 preceding tasks and #412 HOLD.

## Lean implementation and canonical ABI follow-up

Commit 2825c64 removes four uncalled internal crypto helpers and two re-exports,
net 46 lines removed. Main Crypto tests passed 8/8 and Runtime cargo check
passed. Fresh independent caller tracing approved the exact deletion.
Commit fc35263 integrates e0442a3, reusing canonical rich capture bytes within
the existing writer transaction. Independent review verified omitted fields,
noncanonical overlays, identical output bytes and the retained 7/5-query budgets.
Author paired 1-MiB debug samples measured 12.14% and 13.40% lower capture time.
Main replay passed both rich-capture cases, including the explicit ignored
cost sample. Median capture cost was 21,903 versus 18,930 us/op with identical
bytes. Log is cargo-2026-12-28T15-22-24-719Z.log. An initial file-name test filter
matched zero tests and supplies no pass evidence. These measurements cover
capture-phase costs on the recorded Windows host.

Commit 660e4c4 declares the already emitted metadata_code in the canonical
Core ABI response schema, limited to unsupported_metadata or invalid_metadata
with engine status 6. Actual NativeCore fail-first replay rejected the old
schema. All four native schema-parity tests passed after the correction.
Fresh independent review verified the source, logs and 28 schema truth-table
cases. Generic legacy envelopes remain valid. Cloud transport is unaffected.
Repository verification after these changes passed 94 checks with one platform
skip. Full-suite and artifact results from older heads retain their named scope.

Commit 5ea8893 retires the sealed review writer and dispatcher after confirming
that only tests and historical probes called them. Production reviews continue
through the existing structured writer. Fixture-owned SQL creates historical
sealed review evidence, preserving real triggers and negative rollback checks.
Fresh independent source/evidence review passed. Production review.rs is 27
lines shorter. Main rebuilt both historical probes against candidate 5ea8893.
Populated upgrade/reopen retained exactly two memories, two pending operations,
one review, one grant and one query. Portable snapshot retained source evidence.
The native upgrade probe passed integrity, wrong account/key rejection, future
marker refusal with exact live bytes and authenticated restore/reopen. Logs are
review-populated-5ea8893.log and review-upgrade-5ea8893.log under the candidate
artifact directory. The frozen input database was not modified.

Main combined five-library suite at 5ea8893 passed 846 tests with zero failures.
App 301, Commands 299, Storage 225, Crypto 8 and Protocol 13 passed. Eleven
ignored cases remain separate, including two App rehearsals, one Commands
benchmark and eight Storage cases. Rich-capture's ignored cost case was run
explicitly as recorded above. Raw combined log is
E:/respire-preview-targets/candidate/cargo-2026-12-28T15-25-04-537Z.log.
Initial unversioned protocol selection was ambiguous and ran no tests. The
passing command selected respire_protocol@2.0.0-dev.17. The unchanged native
panic guard passed 416 changed Rust files, the line ratchet passed and repository
checks passed 94 with one platform skip.

Regular CI run 52320116594 at ebd3610 passed all relevant jobs and ci-gate.
Compiled run 52320026005 passed Windows and Linux. macOS was cancelled before
runner acquisition, with annotations recording hosted-runner capacity constraints.
These older-head results do not qualify later commits or the macOS artifact.

Current #395 optimized Storage replay at dd70868 passed all 48 cases,
63 verified backups, 96 cold opens and 18 interruptions with zero budget breaches.
Maximum migration time was 15.6456214 s, RSS 34,766,848 bytes and additional disk
634,948,568 bytes. Binary SHA-256 is
8a672bcaf2bd90042620d1ae1d33d92fafd06662f20a79eb3506dddb14a98689.
Evidence E:/respire-preview-targets/p395/evidence-rjs40aj1/observations.jsonl has
SHA-256 c1eac23e2f59269db8c3fd3decacacf7a2f73e1475275d3a190d54531b5460aa.
An initial isolated-Python launch could not import its sibling module and ran no
cases. The normal script entrypoint then completed the recorded native replay.

The [51-task reconciliation](reconciliation-412.md) records scoped evidence,
remaining compatibility cells, independently reviewed recovery corrections and
bounded ordinary openers. At 7b4bdda the combined libraries passed 853 tests with
zero failures and 11 separately gated ignores. Windows private debug-package
recovery passed. #411/#412 remain HOLD for remaining platform and final gates.

## External evidence and completion limits

Issue #363 needs sanitized operator evidence of deployed API revision, immutable
image/package identity, effective DB/schema/auth/ingress configuration and
supported-client floor. Pinned packaging source fb370b2 and an expired artifact
do not prove the active deployment. No production query is authorized.
This limits baseline and final acceptance while isolated engineering continues.

An earlier worker-wide run attempted public model fallback URLs, with no successful
download reported. Final owned scenarios use loopback/local assets only.
An earlier old-CLI stop hit the default Runtime and received 409. Its original
process remained running. Subsequent work does not probe or stop that process.

Published 2ec6be4 has +46,647/-6,586 lines. Explicit whole-file test proof moves
609 additions into tests, leaving product paths +15,988/-4,995, still including
inline tests. Overall lean acceptance remains HOLD. Combined libraries at 1d31514
passed 877 with zero failures and 11 gated ignores. The two-line test-only delta
at 2ec6be4 passes its targeted regression and the unchanged panic guard.
Final Windows native/privacy evidence, the 13fde56 resource replay and platform
CI are scoped in the reconciliation. The earlier 17c77f6 robot REJECT is retained;
its threads have individual dispositions and exact-head review remains pending.
