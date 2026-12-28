# Preview #363 historical offline writes

**HOLD** · 2026-12-28 · task/history363 · independent review pending.
Windows x64 10.0.26300, Node 26.13.0. Source checkout
69bcf44864ebc33a6e7fd9ef8e03fc91e1676878 plus the adjacent probe.
All five writers completed title edits and normalized the raw kind. Both
monolithic writers silently dropped ordered links and extended metadata.

## Reproduction

Run from this worktree with the read-only binary and model directories below.
Use the matching Windows x64 rows in [the inventory](legacy-releases.csv).
The script checks executable SHA-256 before launch. The two helper hashes are
specific to the provisioned builds of [seed](../crypto/seed-runtime-vault-case.rs)
and [receipts](legacy-receipts.rs). See [build inputs](legacy-readers.md).

~~~powershell
node test-cases/fixtures/db/history-363.mjs ../../p363/respire/target/363 ../../mono363/model ../../mono363/m3
~~~

| File | Release or helper | SHA-256 |
| --- | --- | --- |
| first.exe | respire-cli v1.0.6-dev.37036634228 | 3041f924bfed5103cc0695a6621ff7400aec88aba05e74d0dd5c5402499b5d26 |
| firststable.exe | respire-cli v1.0.7 | c708bc5317cb1e29f4640550995b0656fb661439a1e554155a383a0fc849ac64 |
| old.exe | respire-runtime v1.0.21-dev.17 | ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a |
| stable.exe | respire runtime-v2.0.4 | feb1534f62f68fd611583f4be5481820c0f5c68c05e68ce5797e0efb902c30c9 |
| preview.exe | respire runtime-v2.0.5-dev.1 | 700509bd42fc1b28d3ec7227a9e1000db61ff0875bf83905bb38dedb194ff1a1 |
| build/debug/seed.exe | Synthetic row insert | cd20af423b4692270b2c2f76eca0eb03c630cddeb1fb2802a7777b570b5e99ca |
| build/debug/receipts.exe | Storage receipt injection | f35426a8921415a0c78494b3402a1464583da0f92d88b2a0f47770a66a75a4d3 |
| model/tokenizer.json | Standalone BGE | 7dfbf1966ebf99d471c3796e9b457329d2b2182b817e144f1e904b957745c839 |
| model/onnx/model.onnx | Standalone BGE | 5e5619f7cca7380b824d329c157dba10bee7cc00d0c139e82fdb7906051b8e4f |
| m3/tokenizer.json | BGE-M3 | 6710678b12670bc442b99edc952c4d996ae309a7020c1fa0096dd245c2faf790 |
| m3/onnx/model_fp16.onnx | BGE-M3 FP16 | 4f1a646a3d4f39985589e9991a717044ede8278617fe55e3d246838bc05055e9 |

The standalone binaries use ONEMEMORY_MODEL_DIR. Dev.17 with RSRS_M3_DIR
alone requested model_quantized.onnx. Setting RSRS_MODEL_VARIANT to fp16
also produced that error. Before the first open the fixture therefore selects
Xenova/bge-m3 revision 4de13258303883538bd53b696b452bf8099f0858 in the
synthetic database's meta table using the saved CPU ONNX profile format.
It points directly to the verified FP16 weights and tokenizer. All subsequent
business mutations go through the published binaries.

Each case starts in a new disposable directory under target/history-363 with
isolated homes and data, with autosync disabled. Both standalone CLIs and
dev.17 receive only public synthetic Vault v3 factors in the disposable
legacy session. The two 2.x Runtimes use synthetic v4 HTTP unlock. The CLI
creates its own onememory.db via a direct missing-ID read. Using the later
dev.17 schema for monolithic writes initially failed with
`no such function: rsrs_witness_source_v1`. Only Runtime cases use copies of
the frozen dev.17 database. The CLI uses --direct throughout. Runtime cli.exec
uses ephemeral loopback after matching health and the private endpoint to the
child PID, executable digest, data directory, instance and URL. The harness
stops its children and removes profiles. Repeat with fresh inputs for recovery.

## Observed local history

Seed six clean rows using unmarked onememory or marked rsrs:v1: envelopes.
The main row has raw kind `" Context "`, two ordered see_also IDs, a 620-character
Unicode prefix and a distinct tail. A second copy tests reparenting before
any title edit. Two knowledge rows independently test update and attach with memory_contract 1
and artifact.future.values containing null, a number and a string. The other
two rows serve as parents. For each successful write compare the full decoded
JSON, allowing a fresh timestamp and title editor identity, and assert the
specific deltas below. A zero exit means the historical observations reproduced,
including losses.

| Binary | Title update | Raw reparent | Extended update / attach | Pending after reopen / after delete and reopen |
| --- | --- | --- | --- | --- |
| first | Kind became context, links lost | Raw kind kept, links lost | Both lost links, contract and entire artifact | 6 / 7 |
| firststable | Kind became context, links lost | Raw kind kept, links lost | Both lost links, contract and entire artifact | 6 / 7 |
| old | Kind became context, links kept | Raw kind and links kept | Both refused unknown metadata | 4 / 5 |
| stable | Kind became context, links kept | Raw kind and links kept | Both refused unknown metadata | 4 / 5 |
| preview | Kind became context, links kept | Raw kind and links kept | Both refused unknown metadata | 4 / 5 |

Across five profiles, 29 writes, 11 refusals and ten reopen checks matched
the expected outcomes. Each writer also moved the edited row through both
parents while retaining its edited title and complete body.
All five rejected self-attachment with `cannot attach to itself`. The three
Runtimes returned `unsupported_metadata: unknown metadata fields` on the
extended rows. Each refusal preserved the selected head fields and full outbox.
Each successful write appended one pending row with the previous operation for
that object as parent. The dirty head matched the operation's sealed bytes,
delete flag and timestamp. Both restarts preserved every ordered outbox column,
including identities, bases, ciphertext and nonces. The final forget retained
the previous readable payload under a tombstone. The monolithic counts include
one operation on each extended row.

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
