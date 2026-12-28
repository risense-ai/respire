# Preview qualification ledger

Updated 2026-12-28 UTC. Original GOAL deadline is 2026-12-29 03:38:05 UTC.
This ledger records draft observations. Issue acceptance follows acceptance.md.

## Branch and execution boundary

- Main source is 67d1dac, including merged #359 at 410c3cc.
- Remote Preview currently contains baseline and planning evidence at 5893ae5.
- Combined work is in task/candidate and draft PR #414, whose base is Preview.
  Per-issue work and independent review use separate worktrees. The qualification
  branch is task/plaintext-preview-qualification. No product release was published.
- All observed Runtime and database operations use disposable synthetic profiles
  and owned loopback services. Production equivalence remains an external input.
- Main thread and new workers use GPT-6.1 Sol with Medium effort after the user
  requested a model change. Existing completed receipts retain their authorship.

## Milestone evidence

| Milestone | Observed draft evidence | Remaining qualification |
| --- | --- | --- |
| M20 | #361 inventory, #362 readers and #365 frozen budgets accepted. #359, Windows historic clients and disconnected Linux V1 writer exercised. | #363 active deployment artifact and effective configuration unknown. #364 and #366 cannot receive unconditional baseline acceptance. |
| M21 | Structured CRUD, ordered import links, reversible deletion, permanent clearing, witness and keyless recall have focused passing checks. | Exact combined-head independent #374 replay and final lifecycle rerun. |
| M22 | Version snapshots, delayed receipts, epoch archives, conflict decisions and restoration exercised. | Independent #380 review on 7b3c2ce passed 87 targeted checks and 16 independent SQL assertions on Windows synthetic data. Complete gate and final-head rerun remain open. |
| M23 | Independent #387 review on db08852 passed 37 targeted checks and three transport modes against fb370b2. Later combined egress suite passed 21 cases. | Actual Runtime switching during single-record fallback, packaged matrix, prerequisite and deployment qualification. |
| M24 | Frozen #359 comparison and Windows storage recovery receipts described below. Independent #397 found no loss in its synthetic ledger but its exact test build failed. | Corrected import is present in 7b3c2ce. Exact-head native audit, multi-store admission and supported-platform coverage remain open. |
| M25 | Actual isolated CLI and MCP CRUD, mutual reads and recall; failed explicit sync preserved local reads. Bilingual Client2 and detached snapshot drafts exercised. | Draft fixes for coordinated structured backup restore, keyless shadow/non-shadow model switching and explicit native fixture creation are integrated through a6a50da. Independent review, child-binding follow-up and final UI/runtime integration remain open. |
| M26 | Three #359/Preview transport rehearsals and three dual-client recovery tests. Five captured server sinks and separate Client2 telemetry fixture had zero body-tail marker matches. | Field-complete privacy captures, package/platform qualification, all frozen resource caps, independent #411 and recommendation #412. |

## Native CI checkpoint

The first dispatched native CI ran 21aa4d0 before rebasing the candidate onto
Preview 5893ae5. Run 52268629046 completed with failure. Core, CLI, Client2,
contracts, installer and four native owner-credential jobs succeeded. Linux x64
and ARM64 App suites each had 289 passed, two failed and two ignored tests.

The observed failures were test-file panic-guard classification, a YAML scalar
unsupported by the minimal Mock parser, missing Mock library routes, implicit
legacy initialization in owner-handshake fixtures and two Unix tests applying
private-snapshot checks to ordinary live databases. Focused corrections are
integrated through a6a50da. Repository verification at that head passed 94 checks,
with one skip, and the source line ratchet. A new full native run is
required. Mac ARM jobs were cancelled and have no passing receipt from this run.
No native failure is waived by the Windows targeted evidence.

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
