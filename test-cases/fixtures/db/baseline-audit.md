# M20 independent audit · #366 HOLD

2026-12-29 · Windows x64 · Codex offline review of 0ed30ce35ba60e16f1c513c4fb6aadef0a29f4c0.
Runtime traces use Git objects at #359 (410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2).

[Acceptance](../../../openspec/changes/adopt-plaintext-local-sqlite/acceptance.md)
maps 11 requirements (4 local, 4 sync, 3 migration) to owners and checks.
[Qualification](../../../openspec/changes/adopt-plaintext-local-sqlite/qualification.md)
records #361, #362 and #365 accepted. [Catalog](inventory/catalog.md) and
[wire map](inventory/wire.md) cover storage and serializers. A separate native
[inventory replay](inventory/README.md) at 20bd19582e79084f9026d06de8a0b857ca2de0f5
matched 24 tables, 157 columns, 33 indexes, 29 triggers and 20 sync DTOs.
It rejected 15 mutations with zero unclassified inputs. On Windows, link against
the provisioned DirectML import library and put its DLL on PATH.
Keep Runtime as sole writer, SQL access read-only and sync opt-in.

**#363 HOLD.** [Server evidence](server-equivalence.md) says “Source match PASS.
Deployed build and effective configuration UNTESTED.” Require sanitized running
revision, immutable package identity and effective settings. [Reader evidence](legacy-readers.md)
leaves early standalone v4 credential isolation and separate CLI v1.0.10
stable packaging unverified. No live queries or new cloud dependency.

**#364 independent checks.** From this directory, `py -3 -B verify_comprehensive.py`
verified seven selected populated tables and 29 triggers on SQLite 3.49.1 (v0). An in-memory
backup matched every populated row. Deleting the sole pending row changed only
sync_outbox while quick_check still returned ok. Rollback restored equality.

Separately ran 9c7d2ef's oracle/compare.py and control.sql in memory with four
synthetic heads, two linked operations and hand-specified expected values.
Clean comparison passed. All 17 mutations failed for their expected reasons,
including tail, raw kind, null, nested key, link order, sequence and lost pending
row. Each rollback passed.

A separate read-only reviewer ran the [frozen capture](oracle/README.md)
twice offline. Both runs matched four authenticated heads, two pending
versions and 24 original tables. The second replay also checked equality
after each of 17 rollbacks. The source uses #359 typed and decrypted reads,
while the control uses SQL literals and legacy columns. Neither imports a
migration mapper. The extension control preserves the sealed contract 1 and
artifact despite legacy SQL 0 and NULL. PASS for the synthetic oracle only.
#363 remains a prerequisite for formal acceptance.

## #359 edit and uploads · source review only

[Writer](writer-359.rs) reparents child then changes its title. Reparent keeps
`" Context "`, edit yields `"context"`. Preserve the original spelling as evidence.
In app/src/auth/runtime_memory.rs the edit opens one active row, stamps, validates
and seals once. Storage local/resident.rs rechecks live ciphertext under an
immediate transaction. The dirty write fires local/sync_schema.sql capture
with the prior pending op as parent and empty embedding. No upload reseals it.

app/src/sync.rs drains local/sync.rs pending rows by sequence through a fixed
boundary. app/src/transport/remote.rs sends these relative routes.

- V2 /v2/push/batch carries epoch and operations (op_id, base_rev, parent_op_id,
  sealed blob). Check receipt count, ordered IDs and status before commit.
  An established epoch forbids downgrade.
- Before binding, capabilities 404 permits V1 /push/batch. Clone blobs into
  items with id, ciphertext, nonce, empty embedding_enc, updated_at and deleted.
  Only batch 404 retries ordered single /push with the same fields. Match
  replacement count, map false to legacy_rejected and pull again.
- /v2/conflicts/resolve sends epoch and decisions with optional restore_op_id.
  /forget sends only id. Neither carries a second body.

Tuple-based dirty clearing cannot prove head identity after A → B → A.
The fixed size estimate cannot prove smaller negotiated limits. Keep both open.

## #365 receipt replay

`node --test perf/verify.test.mjs` passed 4/4. Independently sorted each of five
100-write runs in [Windows samples](perf/windows.jsonl) and took maxima of ranks
50 and 95. Exact-ID forget caps match [budgets](perf/budgets.json).

| Rows | p50 ns | p95 ns |
| ---: | ---: | ---: |
| 1,000 | 3,399,500 | 4,756,300 |
| 100,000 | 1,491,800 | 6,418,400 |

Both top-level statements visit one indexed row each with zero full-scan steps.
`node perf/verify.test.mjs --gate` reproduced both expected whole-request failures.
The [accepted budget](perf/README.md) measures extra I/O over live authorization.
Authenticated and authority-only I/O both equal [400, 0, 4100] at each size.
Warm cache and incremental I/O are zero. Retain live authorization.

100 offline 1 MiB versions survive. The 64 KiB control clears live queue bytes
after synthetic receipts. Windows, Linux and macOS ceilings match the capacity
model (320/24 MiB queues, 256 MiB source, 512 MiB RSS, 1,536 MiB extra disk,
200 + 64 seconds rounded to 300). No fresh host timings, telemetry replay,
network delivery or cross-platform qualification. Hold #366 pending #363 and #364.
