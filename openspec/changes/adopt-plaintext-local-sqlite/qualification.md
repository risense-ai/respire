# Preview qualification ledger

Updated 2026-12-28 UTC. Original GOAL deadline is 2026-12-29 03:38:05 UTC.
This ledger records draft observations. Issue acceptance follows acceptance.md.

## Branch and execution boundary

- Main source is 67d1dac, including merged #359 at 410c3cc.
- Remote Preview currently contains baseline and planning evidence at 5893ae5.
- Combined work is in task/candidate and PR #414, whose base is Preview.
  Per-issue work and independent review use separate worktrees. The qualification
  branch is task/plaintext-preview-qualification. No product release was published.
- All observed Runtime and database operations use disposable synthetic profiles
  and owned loopback services. Production equivalence remains an external input.
- Main thread and new workers use GPT-6.1 Sol with Medium effort after the user
  requested a model change. Existing completed receipts retain their authorship.

## Required PR review

Every submitted commit is pushed through a PR targeting Preview. PR #414 was
marked ready. The latest observed asura-reviewer[bot] acknowledgement is
in-progress on ea53cb1. That acknowledgement does not approve subsequent heads. CodeRabbit automatic incremental review now includes
Preview. Each later head needs fresh bot review and affected test evidence.
No direct Preview integration is accepted in place of this review.

Windows full suites at f78bf77 passed 301 App and 220 Storage tests, with no
failures. Seven Storage resource/fixture cases require separate execution.
Repository verification passed 94 checks with one platform skip and zero failures.
Commit ea53cb1 corrected raw JSON export. A fresh independent audit closed the
normalization finding using nine exact-byte JSON cases, both output filters and
six malformed controls. Its harness stubbed decryption, so native authentication
and packaged compatibility acceptance remain open.
Count and history namespace fixes are integrated at 221ce5a and 995c6d6,
with five focused storage cases passing on the candidate.

## Milestone evidence

| Milestone | Observed draft evidence | Remaining qualification |
| --- | --- | --- |
| M20 | #361 inventory, #362 readers and #365 frozen budgets accepted. #359, Windows historic clients and disconnected Linux V1 writer exercised. | #363 active deployment artifact and effective configuration unknown. #364 and #366 cannot receive unconditional baseline acceptance. |
| M21 | Structured CRUD, ordered import links, reversible deletion, permanent clearing, witness and keyless recall have focused passing checks. | Exact combined-head independent #374 replay and final lifecycle rerun. |
| M22 | Version snapshots, delayed receipts, epoch archives, conflict decisions and restoration exercised. | Independent #380 review on 7b3c2ce passed 87 targeted checks and 16 independent SQL assertions on Windows synthetic data. Complete gate and final-head rerun remain open. |
| M23 | Independent #387 review on db08852 passed 37 targeted checks and three transport modes against fb370b2. Later combined egress suite passed 21 cases. | Actual Runtime switching during single-record fallback, packaged matrix, prerequisite and deployment qualification. |
| M24 | Frozen #359 comparison and Windows storage recovery receipts described below. Independent #397 found no loss in its synthetic ledger but its exact test build failed. | Corrected import is present in 7b3c2ce. Exact-head native audit, multi-store admission and supported-platform coverage remain open. |
| M25 | Actual isolated CLI and MCP CRUD, mutual reads and recall; failed explicit sync preserved local reads. Bilingual Client2 and detached snapshot drafts exercised. | Draft fixes for coordinated structured backup restore, keyless shadow/non-shadow model switching and explicit native fixture creation are integrated through a6a50da. Independent review, child-binding follow-up and final UI/runtime integration remain open. |
| M26 | Three #359/Preview transport rehearsals and three dual-client recovery tests. Refreshed basic-field capture and six exported-sink controls are described below. | Field-complete privacy captures, package/platform qualification, all frozen resource caps, independent #411 and recommendation #412. |

## Native CI checkpoint

Native CI run 52290784191 at 2ccbc34 completed with failure. Core, Client2,
contracts, docs/fixtures, installer and Windows/Linux owner checks passed.
Guardrails failed test-code classification, CLI failed selected-image resolution,
and both Linux Runtime architectures failed Commands fixtures (275 passed,
21 failed). App and Storage passed on both architectures before Commands.
Mac ARM owner jobs were cancelled and have no passing receipt from this run.

Guard classification and included-test compilation are corrected through f78bf77.
Its Windows Commands selection passed 147 with zero failures and one fixture case
ignored. HTTP and explicit local business fixtures are corrected through 3d7c1a8.
Commit 9c2b5b3 explicitly initializes the remaining six metadata/review fixtures.
Full Windows Commands passed 293 with zero failures and one performance case
ignored, both at 9c2b5b3 and after the reset/admission changes at fc9e047. Native CLI
selected-image and retained-session readiness defects remain under correction.

Compiled E2E run 52290791222 at 2ccbc34 also failed. Linux and Windows passed
all eight ordinary scenarios and Golden migration. Linux headless restart eagerly
read an invalid-permission Super file. Windows Client2 real-Runtime tests passed
eight cases and failed V2/native unlock startup. Mac ARM was cancelled. These
failures require root-cause correction and a fresh full native/platform run.
No failure is waived by a targeted receipt.

## Open independent reset findings

Read-only audit at 0a49c92 found missing key/binding authority, ignored child
selection and a retained V1 reset cursor. Commits 04a43f9 and fc9e047 reuse
selected-sync admission and short local identity fences, validate BoundSync before
reset sealing and invalidate the V1 cursor. Fresh independent source review
closed all three original findings with no new P0/P1. Two P2 follow-ups remain
assigned to the same owner. Bound conflict classification and remote-history
capability discovery need logout revalidation, and a retained V1 refetch obligation
needs explicit reconciliation when a restored backup lacks the rejected object.
Rejection evidence must remain intact. Four exact storage reset tests passed on
the combined candidate.

Actual Windows Runtime replay at fc9e047 passed all eight isolated scenarios.
Automatic, manual-child and captured-boundary uploads changed only alpha.
Logout during delayed pull rejected stale replies and preserved local reads.
Child and parent reset sealed selected work without requests or sibling changes.
Bob could not reset Alice-bound edits, and explicit V1 reset accepted cursor 3
after 77 while retaining ciphertext evidence. Runtime SHA-256 was
62dc3a6ea73eed75f55811d09ca7dc2d1af95db31c50069983dd3e58c4000ef8.
These are development-binary receipts, with native platform/package gates open.

Independent earlier SQLite probes passed 22 transactional assertions with
synthetic sealed bytes. They establish transaction behavior only, without native
cryptographic execution. An early worker-wide test run attempted public model
fallback URLs. Its final scenarios and the combined replay used owned loopback
services only, and no successful public model download was reported.

## Queue capacity and raw metadata follow-up

The unchanged explicit sendable queue test failed first at 9c2b5b3 with
26,368,467 live queue bytes against the frozen 25,165,824 cap. Commit 2ad02b4
reuses dependency-aware maintenance after V2 acknowledgement and before echo
pull. All three resource cohorts passed, with peak 13,187,899 bytes, 100 receipts,
zero eligible inbox/outbox payload after cleanup and one retained canonical head.
Oversized edits retained all 100 operations and visible refusal. Unbound edits
created no cloud operations. Three ordinary offline recovery scenarios and 15 App
sync cases passed. Fresh independent source review found no P0/P1/P2 in this
three-line delta and inspected the raw resource log without native execution.
Final matched-host timings and platform qualifications remain open.

Independent #374 audit at 9c2b5b3 reproduced a P2 preservation defect where a
title-only edit adds null members to an untouched minimal artifact object.
The complete original remains in the structured column before the edit. Shared
edit-origin preservation is under correction, with no second metadata authority.
The audit replayed all frozen stock-SQLite comparators successfully. Scope PASS
is held until a fail-first native regression and corrected delta are reviewed.

## Frozen conversion receipt

The unchanged #364 oracle at 9c7d2ef checked candidate conversion output through
stock SQLite. Three converter tests passed. Four heads, two ordered pending
versions, eight links and 24 original tables matched. Seventeen independent
corruptions were rejected, followed by a restored clean control.

The scripts are record_conversion/compare_frozen.py,
startup_schema/upgrade/compare_verified.py and sync/compare_pending.py under
apps/runtime/crates/storage/src/transport/local. The private execution target is
E:/respire-preview-targets/candidate/oracle. These synthetic receipts do not
establish production or whole-package compatibility.

## Windows storage recovery receipt

The refreshed #395 rehearsal completed 48 cases, 63 verified backups and
96 cold opens. It includes 18 process interruptions, disk exhaustion, contention,
committed WAL, V0/V1 source stores, 100,000 rows and 100 one-MiB bodies.
No frozen cap breach was observed. Maximum recorded migration time was 16.679 s,
peak RSS 34,807,808 bytes and additional disk usage 634,948,568 bytes.

Observations are retained locally at
E:/respire-preview-targets/p395/evidence-aw7lb347/observations.jsonl with SHA-256
8edf4657b7aeb4eabe50b51857820f0a9f9a556271140fde88019574d072e1e2.
The exact supplied storage test binary predates subsequent unrelated local
changes. Multi-store application admission and package acceptance need their own
receipts. Independent review must identify the exact tree it examined.

## External evidence required by #363

An operator must supply sanitized evidence of the running API revision,
immutable image/package identity and applied effective configuration. The last
successful packaging source matches fb370b2, but its expired artifact and absent
deployment receipt cannot prove the active deployment. No live query is planned.
Continue isolated candidate work while this baseline acceptance remains open.

## Refreshed Windows privacy receipt

The three real #359/Preview modes passed again with Runtime SHA-256
498e635f66f4fb869847ab10098ae0db4af63a0fbb297c1bcae0b3049c4c0376.
The production tree was bde8fa9, with later test-only declarations. Old-only
before/after and both mixed directions passed create, read, edit, reparent and
delete. Migration retained the pre-upgrade pending record and keyless cold reads.

Capture E:/respire-preview-targets/candidate/scan409-04 contains 18 distinct
markers for content tails and basic REST title, tags and project values. The
scan saw 57 nonempty requests, 727 rows across 20 tables, 401 history rows,
15 log lines, one actual Client2 telemetry POST and an independent 727-row
COPY data snapshot. All six sinks had zero marker hits. Independently exposing
a marker in each exported sink returned failure for that sink only, six of six.
Actual Client2 telemetry emitted one 511-byte POST and none after opt-out.

Extended metadata is UNTESTED in this loopback capture because its existing
write gate is disabled. An exploratory extended write returned the expected
memory_metadata_v1_disabled conflict, before data creation. The independent
COPY export is data-only and has no whole-cluster restore receipt. Client2
telemetry uses a separate synthetic test in the same checkout. These limitations,
full field coverage, package identity, native platforms and #363 remain open.
The scanner correctly retains HOLD even when its process exits zero.
