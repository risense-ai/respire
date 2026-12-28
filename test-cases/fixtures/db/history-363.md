# Preview #363 historical offline writes

**HOLD** · 2026-12-28 · task/history363 · independent review pending.
Windows x64 10.0.26300, Node 26.13.0. Source checkout
cedb4e6f1dcf9c0c51c7813a6c302600dda59f0e plus the adjacent probe.
The monolithic writers silently lost fields. The 2.x title edits changed raw kind.
Successful 1.x title edits remain UNTESTED because the offline BGE assets were absent.

## Reproduction

Run from this worktree with the read-only artifact directory as argument.
Use the matching Windows x64 rows in [the inventory](legacy-releases.csv).
The script checks executable SHA-256 before launch. The two helper hashes are
specific to the provisioned builds of [seed](../crypto/seed-runtime-vault-case.rs)
and [receipts](legacy-receipts.rs). See [build inputs](legacy-readers.md).

~~~powershell
node test-cases/fixtures/db/history-363.mjs ../../p363/respire/target/363
~~~

| File | Release or helper | SHA-256 |
| --- | --- | --- |
| first.exe | respire-cli v1.0.6-dev.37036634228 | 3041f924bfed5103cc0695a6621ff7400aec88aba05e74d0dd5c5402499b5d26 |
| firststable.exe | respire-cli v1.0.7 | c708bc5317cb1e29f4640550995b0656fb661439a1e554155a383a0fc849ac64 |
| old.exe | respire-runtime v1.0.21-dev.17 | ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a |
| stable.exe | respire runtime-v2.0.4 | feb1534f62f68fd611583f4be5481820c0f5c68c05e68ce5797e0efb902c30c9 |
| preview.exe | respire runtime-v2.0.5-dev.1 | 700509bd42fc1b28d3ec7227a9e1000db61ff0875bf83905bb38dedb194ff1a1 |
| build/debug/seed.exe | Synthetic row insert | cd20af423b4692270b2c2f76eca0eb03c630cddeb1fb2802a7777b570b5e99ca |
| build/debug/receipts.exe | Storage receipt injection | b6766682ead67caef13a1bc148b9ccc2736664c3c2eb351d4e1cf977b1581007 |

Each case starts in a new disposable directory under target/history-363 with
isolated homes, data, synthetic Vault v4 factors and autosync disabled. The CLI
creates its own onememory.db via a direct missing-ID read. Using the later
dev.17 schema for monolithic writes initially failed with
`no such function: rsrs_witness_source_v1`. Only Runtime cases use copies of
the frozen dev.17 database. The CLI uses --direct throughout. Runtime cli.exec
uses ephemeral loopback after matching health and the private endpoint to the
child PID, executable digest, data directory, instance and URL. The harness
stops its children and removes profiles. Repeat with fresh inputs for recovery.

## Observed local history

Seed four clean rows using unmarked onememory or marked rsrs:v1: envelopes.
The main row has raw kind `" Context "`, two ordered see_also IDs, a 620-character
Unicode prefix and a distinct tail. A knowledge row carries memory_contract 1
and artifact.future.values containing null, a number and a string. The other
two rows serve as parents. For each successful write compare the full decoded
JSON, allowing a fresh timestamp and title editor identity, and assert the
specific deltas below. A zero exit means the historical observations reproduced,
including losses.

| Binary | Title update | Attach then move | Extended update / attach | Pending after reopen / after delete and reopen |
| --- | --- | --- | --- | --- |
| first | Core error 6, bge model not found | Raw kind kept, links lost | Same model error / links, contract and entire artifact lost | 3 / 4 |
| firststable | Same model error | Raw kind kept, links lost | Same model error / links, contract and entire artifact lost | 3 / 4 |
| old | BGE-M3 quantized files missing | Raw kind and links kept | Both refused unknown metadata | 2 / 3 |
| stable | Edited, kind became context | Normalized kind and links kept | Both refused unknown metadata | 3 / 4 |
| preview | Edited, kind became context | Normalized kind and links kept | Both refused unknown metadata | 3 / 4 |

Across the five profiles, 19 writes and 16 refusals matched the expected
outcomes. All ten reopen checks passed. All five rejected self-attachment with `cannot attach to itself`. The three
Runtimes returned `unsupported_metadata: unknown metadata fields` on the
extended row. Each refusal preserved the selected head fields and full outbox.
Each successful write appended one pending row with the previous operation for
that object as parent. The dirty head matched the operation's sealed bytes,
delete flag and timestamp. Both restarts preserved every ordered outbox column,
including identities, bases, ciphertext and nonces. The final forget retained
the previous readable payload under a tombstone. The monolithic counts include
one operation on the extended row.

## Rejection at the storage boundary

The separate [V1 probe](legacy-receipts.rs) injected decoded legacy_rejected
receipts into the baseline storage implementation. Exact output follows.

~~~text
restart=3 rejected_parent_pending=2 rejected_head_dirty=0 history_after_maintenance=2
~~~

A receipt count mismatch failed. Rejecting the first operation left two pending
children. Rejecting the rest cleared dirty state with zero applied and collapsed
all three statuses to legacy. Maintenance before refetch removed the rejected
head from history. A restart retained that head in memories until a synthetic
winner replaced it at cursor 4. Only the first two history entries remained.
Preserve the original pending snapshots when testing recovery in #384.

Server rejection, network retry, V2 negotiation, other OSes and mixed writers
remain UNTESTED here. Local command refusals and the storage injection provide
separate evidence. No per-release delivery or rollout verdict.
