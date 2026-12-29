# Preview #363 · historical readers and encrypted data

**HOLD** on 2026-12-28. Owner: task/363-baseline. Independent replay pending.
Windows x64 10.0.26300, Node 26.13.0. Runtime baseline #359 is
410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2. Probe checkout
1e29c111c8a3329825378a23211935a083e221b2 has the same Runtime sources
except the package version and lockfile version bump. Use these probes at
that revision, including the storage observation of legacy loss.

## Local replay · 2026-12-29 UTC

Windows x64, Preview `0ed30ce35ba60e16f1c513c4fb6aadef0a29f4c0`. The three release
feeds matched every previously recorded asset. Added 14 raw assets for
[CLI 2.0.3](https://github.com/risense-ai/respire/releases/tag/cli-v2.0.3) and
[Runtime 2.0.5](https://github.com/risense-ai/respire/releases/tag/runtime-v2.0.5),
both tagged at `f6365eecea7630c5c2d87325a1fba7536fdb7c3c`.
The [earlier inventory](support-roster.md) retains its original feed counts.

Downloaded the Runtime Windows x64 executable and verified SHA-256
`5fb9166093e60632aafec7e29d627875b198ada8221af2b9c0e1db96808f6138`.
Ran the [compiled Runtime probe](../crypto/README.md) with this digest and
the local seed built below. All eight Vault v1–v4 and domain combinations
returned 409 with the same instance still unready, then returned 200 and
became ready. Each legacy RPC read matched the exact UTF-8 content.
This covers the Windows Runtime executable. CLI and other new assets were
inventoried only. The older standalone v4 limitation below still applies.

Replayed the pinned dev.17 Runtime and dev.6 CLI pair below from fresh
profiles. All eight direct and RPC reads matched. The marked v4 case
also returned the new parent and preserved the body after attachment.

Ran [sync-359.mjs](sync-359.mjs) with the same 2.0.5 executable and the
isolated fb370b2 service (Windows x64 executable SHA-256
`9c0ce5d069787ed29c69f674fd936e4f338df8aaa01d58776d344ab9c9ef7b72`).
All three two-device cases passed create, read,
edit, reparent and delete. The long-body marker stayed out of captured
requests. V2 used /v2/push/batch. The relay simulated capabilities 404 for
V1 /push/batch and additionally batch 404 for single /push. These cases
measure client fallback against a frozen service with fresh synthetic users.

The offline fixture commands below reproduced the schema, comprehensive DB,
eight native positive and negative vector checks, and V1 receipt counts
(3 after restart, 2 pending after parent rejection, 0 dirty after final
rejection, 2 retained history rows). Recreate the disposable profiles for
replay. See the [semantic comparison](oracle/README.md) for the separate
frozen #359 reader.

## Release inventory

[Release SHA-256 table](legacy-releases.csv) pins 1,240 raw executables from
185 component releases (117 CLI, 68 Runtime). Each row identifies a release
in risense-ai. Prepend rsrs- for CLI or rsrs-runtime- for Runtime to the
platform column to get the asset name. Empty cells mean that exact raw asset
was absent from the retrieved feed. Recheck each repository with

    gh api --paginate 'repos/risense-ai/REPOSITORY/releases?per_page=100' --jq '.[] | .tag_name as $tag | .assets[] | [$tag,.name,.digest] | @tsv'

Compare by repository, tag and full asset name, retaining duplicate tags across
repositories. The CSV SHA-256 (LF) is
73820e45db2c4900c45aa9b9a0c8ec41f69b546fd88e5191c4b1c070d571edf7.
Keep the monolithic 1.x CLI, split 1.x CLI/Runtime, split 2.x previews and
monorepo 2.x stable and preview families in scope. Client2 and thin CLI
use Runtime for storage. The existing released-old pair includes
respire-cli v1.0.21-dev.6 (425f397db2a64347d3d27fa93db630fad6b9b520)
and respire-runtime v1.0.21-dev.17 (1d8a1bda4b6c43ec4df0dad8f4578908e13ba322).
The Windows x64 pair ran together below. Other platforms remain UNTESTED.

The earliest V1-capable Windows CLI found in these feeds is v1.0.6-dev.37036634228.
Its [transport](https://github.com/risense-ai/respire-cli/blob/ea5015df651dd0bcc225b6176f2d343e061b4479/crates/app/src/transport/remote.rs)
already probes /sync/capabilities (404 permits V1), supports /push/batch
with 404 fallback to /push, and supports /v2/push/batch and paged pull/snapshot.
The first stable tag is v1.0.7 (3cd7e8e3a456ae9131deb0f345552a6e178f8fe1).
The authoritative support floor, any earlier V1-only client and complete
supported platform roster need independent confirmation. Keep all missing
cells open. Release metadata alone establishes neither execution nor support.

## Downloaded Windows x64 binaries

Each local executable matched its CSV SHA-256 before use. Provision with
    gh release download TAG -R risense-ai/REPOSITORY -p ASSET -O NEW_PATH.
Use the [Windows probe](../crypto/verify-runtime-vault-win.mjs) per the
[seed instructions](../crypto/README.md), appending the mode below after
the seed executable. Run in an empty isolated directory. Success requires
the exact ID and complete UTF-8 body from the real reader. Each Runtime
reported business_executor and mcp_server at /api/health. These describe
local RPC. Server sync negotiation requires its own receipt.

| Repository and tag | Mode | Observed |
| --- | --- | --- |
| respire-cli v1.0.6-dev.37036634228 | --onememory | Direct show matched v1, v2 and v3 unmarked |
| respire-cli v1.0.7 | --onememory | Direct show matched v1, v2 and v3 unmarked |
| respire-cli v1.0.10-dev.4 | --onememory | Direct show matched v1, v2 and v3 unmarked |
| respire-runtime v1.0.21-dev.17 with respire-cli v1.0.21-dev.6 | --dev17 CLI_PATH | Eight exact RPC reads and eight matching CLI reads across v1-v4, both domains. Marked v4 RPC attach then show returned the new parent and identical body |
| respire runtime-v2.0.4 | default | Eight exact RPC reads, eight wrong factors returned 409 and left the store unready, eight correct unlocks returned 200 and ready |
| respire runtime-v2.0.5-dev.1 | default | Same eight reads and 409/200 pairs. Release source 67d1dac36606546f55dbfd42adc0036266a7c6ed |

### Synthetic factor replay on Windows x64

Probe revision based on cedb4e6f1dcf9c0c51c7813a6c302600dda59f0e.
The [v1.0.10 tag](https://github.com/risense-ai/respire-cli/tree/v1.0.10)
and [v1.0.10-dev.4 release](https://github.com/risense-ai/respire-cli/releases/tag/v1.0.10-dev.4)
both resolve to 08e57d648248f7d79f9d711bd4315471be2c39c7. The release API
returned 404 for v1.0.10. The tested executable was the dev.4 asset
(SHA-256 90a535a799fd19aa1016c2b0ad590ab57784027140ab7d891850477c6bdaddc4).
A separately packaged stable binary remains UNTESTED.

Use the CSV x86_64-pc-windows-msvc.exe digest for each reader. Append the
absolute CLI path after --dev17 for paired replay. The probe checks both
image hashes before launch. Each case has a fresh synthetic home, profile,
DB copy and ephemeral loopback port. Use --direct exclusively. Discard the
prior run without that flag that attempted a stop on default port 15169.
The early CLI uses ONEMEMORY_DATA_DIR, onememory.db and ONEMEMORY_RPC_PORT.
The [dev.6 frontend](https://github.com/risense-ai/respire-cli/blob/425f397db2a64347d3d27fa93db630fad6b9b520/cli/src/frontend.rs)
forwards --direct to the resident Runtime. With RSRS_RPC_PORT set and
autostart disabled, the same verified dev.17 PID, image, data directory
and instance served before and after each CLI show. The pair exited 0.
Dev.17 starts ready and lacks HTTP unlock. Wrong-factor HTTP checks are
inapplicable to this mode.

The [early reader](https://github.com/risense-ai/respire-cli/blob/08e57d648248f7d79f9d711bd4315471be2c39c7/crates/app/src/auth.rs)
resolves login before selecting the Vault version. The disposable session
supplies public synthetic pass and secret for v1, an unused synthetic pass
for later versions, super for v2 and v3, and secret_key for v3. Dev.17 v4
uses RSRS_SUPER before native lookup. The early [keystore](https://github.com/risense-ai/respire-cli/blob/08e57d648248f7d79f9d711bd4315471be2c39c7/crates/app/src/keystore.rs)
checks native credentials before ONEMEMORY_SUPER. Each standalone run exited
2 with three exact reads and v4 UNTESTED. Earlier v4 reads on the first two
CLIs do not establish credential isolation. Assertion failures exit 1.
The probe removes each case directory on completion. Restart from the
pinned DB and vector files below. Independent replay remains pending.

## Offline fixture receipts

Use a disposable Rust 2021 package under target/363. Set HOME, USERPROFILE,
RSRS_DATA_DIR, TEMP, TMP and CARGO_TARGET_DIR to dedicated worktree paths.
Use the storage seed dependencies in the crypto README plus respire_crypto
from apps/runtime/crates/crypto, hex 0.4 and tempfile 3. Copy
apps/runtime/Cargo.lock into the package before resolving offline. Set the
three bin paths to seed-runtime-vault-case.rs, verify-runtime-vectors.rs
and [legacy-receipts.rs](legacy-receipts.rs) respectively. Use preprovisioned
native dependencies. Run from the repo root with absolute binary paths.

~~~text
cargo build --offline --manifest-path target/363/Cargo.toml -j 4
node --test test-cases/fixtures/db/schema-fixture.test.mjs
py -3 -B test-cases/fixtures/db/verify_comprehensive.py
node test-cases/fixtures/crypto/generate-vault-vectors.mjs
vectors.exe test-cases/fixtures/crypto/vault-v1-v4.json
receipts.exe
~~~

| Input | SHA-256 | Observed |
| --- | --- | --- |
| respire-1x-synthetic.db | a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d | One schema test passed, marker 0 |
| legacy-encrypted-row.json | 9ff3d60ba6b9ce2649364cc0d87e83ab1bea504b25cb233da1f1df27667ca5c9 | Regeneration input |
| comprehensive-synthetic.db | 33f83225b1441f6d813792add07ea3d5ab0d0748b2ae4f14363b1725f17e2e30 | SQLite 3.49.1, seven populated tables matched, 29 triggers, marker 0 |
| ../crypto/vault-v1-v4.json | e7b82d4180c32960149f6a2ea1ca41f09e52b76d754f63bec6da7d242fec1e92 | Eight deterministic vectors, eight native root and plaintext matches, eight invalid factors rejected |

Vault v1–v4 each cover onememory unmarked and rsrs:v1: marked data.
The RPC fixture seals a structured record with a fresh nonce around the
same text. The native vectors probe reads the frozen ciphertext itself.

**V1 recovery gap.** The storage probe observed

three byte-identical ordered operations after restart, two pending after
parent rejection, zero dirty heads after final rejection, two history rows
after maintenance. It injects decoded legacy_rejected receipts at acknowledge,
where app/src/sync.rs maps a false replacement flag. A count mismatch failed.
The rejected parent stayed with the pending child. Rejection of all three
counted zero applied and collapsed their statuses to legacy. Maintenance
before refetch removed the matching rejected head. After restart the main row
still held it. Applying a later synthetic winner at cursor 4 left the winner,
the two older history rows and no pending work. The rejected reparent was
absent from both current and historical reads. Preserve the pre-receipt
snapshot for replay and require #384 to demonstrate recovery across this
interruption. This test fixes the injection order explicitly. It does not
establish how often a deployed service schedules maintenance in that window.

## Coordinator receipts and open gates

- #359 Windows x64 debug SHA-256 8510290dfa9fcb9904012bbb882163c8222cf040793d956c7e48372078d11ea7.
  Built with cargo build --locked --manifest-path apps/runtime/Cargo.toml -j 4 -p respire_runtime --target-dir ../target.
  buildDevStackPlan on loopback 18359 returned GET /v1/health 200, matched
  child PID and store_ready false on a fresh profile.
- Isolated server fb370b2a49193db64d2530c9af9a2a3895fd231c, deployment artifact
  reference 40853182734. Windows x64 debug SHA-256
  0e32c01336d38e53e00e1dfb4c57aef2139a8dd563d9eecca81436e8c7e4bf3f,
  PostgreSQL 16.16 schema 10, loopback, SMTP disabled. Coordinator reports
  two #359 processes with independent synthetic homes and shared synthetic
  Vault v4 passed dual endpoint and legacy single fallback. Attach the
  coordinator harness receipt and exact capability response for replay.
  Deployed build and configuration equivalence remain UNTESTED.
- Coordinator writer-359.rs observed raw kind " Context " preserved on
  reparent and normalized to context on title-only update_memory_exact.
  Ordered links and long body survived. Both writes refused a nested future
  artifact field without changing ciphertext. Two pending operations survived
  restart. Preserve these observations when evaluating later writers.

Recreate disposable profiles from the pinned originals for every retry.
Hold #363 and dependent gates for roster confirmation, missing binary cells,
deployment identity, old-only service replay across supported families and
independent review. No candidate or release verdict.
