# Preview qualification ledger

Updated 2026-12-29 UTC. The original deadline, 2026-12-29 03:38:05 UTC,
has passed. This ledger records observations, not release or issue acceptance.
[acceptance.md](acceptance.md) and the task prerequisites remain authoritative.

## Local M20 verification · 2026-12-29 UTC

At Preview 0ed30ce35ba60e16f1c513c4fb6aadef0a29f4c0, the
[Windows replay](../../../test-cases/fixtures/db/legacy-readers.md) exercised
Runtime 2.0.5 and the [Linux V1 replay](../../../test-cases/fixtures/db/v1-only-363.md)
used the earliest observed npm package. The [independent audit](../../../test-cases/fixtures/db/baseline-audit.md)
records the frozen #359 oracle, inventory and budget checks. #363 still needs
the operator evidence below and a confirmed support roster. #364 and #366
remain open under the prerequisite rule.

## Cloud integration snapshot

This snapshot is pinned to Preview
`0f3adf866a0a74652e5b07dd3840a9e443f00085`, not to the moving branch tip.
Builds and tests now run in isolated cloud worktrees and disposable profiles.
Only #361, #362 and #365 have formal acceptance. #363 and #407 remain HOLD:
the deployed configuration and support roster, earliest real-service replay
and original six recovery cases still lack the required evidence.

Draft [#414](https://github.com/risense-ai/respire/pull/414), frozen at
`320a4b461e74fc502f4aad0aa90db3fdd7f8b794`, is historical source only.
Its combined tests do not qualify the assembled Preview branch. Each small
Preview PR needs independent source review, an exact-head bot verdict and its
applicable checks. Integration does not enable production conversion or accept
a milestone. No production, main, Develop or release work is authorized here.

| PR | Reviewed head | Preview merge | Integration evidence |
| --- | --- | --- | --- |
| [#426](https://github.com/risense-ai/respire/pull/426) | `6f348a8b18593c76a5dc0a48e733f81869f82c52` | `46828aa4deade4fb2d2b0ed45e706ad65125aaf5` | Dormant structured SQL write/read; independent review, exact-head bot and applicable CI passed. |
| [#428](https://github.com/risense-ai/respire/pull/428) | `ad9a9f9f1a40cc5dfe08a9c2129ca58b337deaba` | `7d3c262f454d2a06438b3c2d40d8cd9bcc13c141` | Existing crypto boundary reused; ten cloud Crypto tests and applicable CI passed, including native Linux, Windows and macOS ARM. |
| [#427](https://github.com/risense-ai/respire/pull/427) | `0025cc88cd60b4470b3bd17372cf1a68784ae5be` | `0f3adf866a0a74652e5b07dd3840a9e443f00085` | Dormant source-trigger fixtures; source review, exact-head bot and other applicable checks passed. Native macOS ARM remains deferred below. |

## Pending native macOS ARM verification

[#427 run 52454529962](https://github.com/risense-ai/respire/actions/runs/52454529962),
job `162294808446`, was cancelled without acquiring a hosted runner. GitHub's
annotations identify macOS ARM capacity constraints; the build and tests did
not execute. This optional check was deferred for Preview integration only.
It is UNTESTED, not a platform PASS. Required checks and real build or test
failures remain blocking.

Track every affected PR, exact head and capacity-only run. Run native macOS ARM
verification on the assembled Preview and retain its exact commit and results
before marking that platform complete. Do not repeatedly restart active queues,
substitute another platform or count fixture tests as native acceptance.

## Historical candidate observations

The following milestone and recovery observations were recorded on 2026-12-28.
The source baseline was `67d1dac`, including #359 at `410c3cc`; the planning
Preview snapshot was `aff115b`. Private combined work used `task/candidate`.
These earlier candidate receipts retain their original heads, paths and limits;
they are not cloud replays or acceptance of the current integration snapshot.
The earlier ledger recorded the user-requested switch of the main thread and
new workers to GPT-6.1 Sol with Medium effort. Existing completed receipts
retain their original author and reviewer identities.

## Milestone evidence

| Milestone | Observed draft evidence | Remaining qualification |
| --- | --- | --- |
| M20 | #361 inventory, #362 readers and #365 frozen budgets accepted. #359, Windows historic clients and disconnected Linux V1 writer exercised. | #363 active deployment artifact and effective configuration unknown. #364 and #366 cannot receive unconditional baseline acceptance. |
| M21 | Structured CRUD, ordered import links, reversible deletion, permanent clearing, witness and keyless recall have focused passing checks. | Exact combined-head independent #374 replay and final lifecycle rerun. |
| M22 | Version snapshots, delayed receipts, epoch archives, conflict decisions and restoration exercised. | Independent #380 audit on 7b3c2ce and pending-purge regression rerun. |
| M23 | Independent #387 review on db08852 passed 37 targeted checks and three transport modes against fb370b2. Later combined egress suite passed 21 cases. | Actual Runtime switching during single-record fallback, packaged matrix, prerequisite and deployment qualification. |
| M24 | Frozen #359 comparison and Windows storage recovery receipts described below. Independent #397 found no loss in its synthetic ledger but its exact test build failed. | Corrected import is present in 7b3c2ce. Exact-head native audit, multi-store admission and supported-platform coverage remain open. |
| M25 | Actual isolated CLI and MCP CRUD, mutual reads and recall; failed explicit sync preserved local reads. Bilingual Client2 and detached snapshot drafts exercised. | Child binding through actual HTTP, coordinated structured backup restore, model-switch regressions, final UI/runtime integration. |
| M26 | Three #359/Preview transport rehearsals and three dual-client recovery tests. Five captured server sinks and separate Client2 telemetry fixture had zero body-tail marker matches. | Field-complete privacy captures, package/platform qualification, all frozen resource caps, independent #411 and recommendation #412. |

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
