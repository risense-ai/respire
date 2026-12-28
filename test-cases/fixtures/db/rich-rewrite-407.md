# Native rich #359 rewrite fixture

This test-only addition covers the gap between rich Preview-to-Preview retention
and actual frozen-client title/reparent attempts. It does not qualify #407.
Use only disposable profiles and the existing owned unchanged server.

## Local native checks without a sync server

```powershell
$env:RESPIRE_PRIVACY_359 = (Resolve-Path '../../legacy359/target/debug/rsrs-runtime.exe').Path
$env:RESPIRE_PRIVACY_PREVIEW = 'E:/respire-preview-targets/candidate/debug/rsrs-runtime.exe'
$env:RESPIRE_PRIVACY_CLI = 'E:/respire-preview-targets/p405create/debug/rsrs.exe'
$env:RESPIRE_407_EVIDENCE = Join-Path $PWD ('target/native407-' + [guid]::NewGuid())
node --test test-cases/fixtures/db/rich-rewrite-407.test.mjs test-cases/fixtures/db/preview-privacy.test.mjs
```

The existing fixture performs supported native controlled-writers enable while
its old Runtime is stopped. The review inventory is synthetic only. Rich known
and unknown specimens reuse the privacy seed, markers, crypto and full Golden
reader. Referenced IDs have actual synthetic rows so a missing-link 404 cannot
masquerade as safe refusal. The #407 specimen uses important association-bearing
records; #409's default seed remains unchanged. No production gate or validator
is changed. The local known case requires successful actual rewrites.

Each actual #359 PATCH requests only title or parent. Successful rewrites may
change only that field, the shipped edit timestamp and modified_by matching an
independent basic-row control. Every other value, type, field presence, nested
object and extension must match. No expected-loss list is used.

A 400/409 must be non-retryable with a semantic metadata/request code. Missing
routes/links, authorization, unavailable stores and disabled gates fail. Refusal
must leave every SQL table/column/typed cell unchanged and the complete original
independently decryptable. An immutable original export precedes each request.
A basic PATCH must succeed in the same enabled store. A cold old Runtime reopen
must retain every business and unconfirmed state value. Completed old journal
reclamation is accepted only with independent server acknowledgements, identical
full local head originals and preserved pending/recovery dependencies; all other
tables and retained queue rows remain fully typed-equal. Preview cold restart compares
the complete post-callback committed state, allowing intentional tested edits.

The reader additionally checks a pinned unmarked onememory Vault vector because
the actual #359 writer uses that shipped namespace. Marked rsrs remains covered
by the existing privacy vector. No new cryptographic construction is introduced.

## Main-owned mixed replay

After exclusive server handoff or in main's own run, use a fresh capture directory:

```powershell
node test-cases/fixtures/db/sync-359.mjs $env:RESPIRE_PRIVACY_359 18363 --preview $env:RESPIRE_PRIVACY_PREVIEW --privacy-cli $env:RESPIRE_PRIVACY_CLI --rich-rewrites --capture <fresh-capture-path>
```

For an independent focused replay, add `--rich-cohort known`,
`--rich-cohort unknown-old-to-new` or `--rich-cohort unknown-new-to-old`.
Unknown cases retain individual FAIL receipts and continue through the remaining
transports; any failed oracle still makes the invocation exit nonzero.

The existing relay performs V2 batch, V1 batch and V1 single without a new server
implementation. All three known cohorts run before either unknown direction,
using independent registered accounts for every cohort and transport. Ordinary
old-only and mixed controls remain separate. An extra old-only pass on a fresh
account follows the known rich attempts. This proves that account's service;
it does not clear the separately retained same-account post-rich failure.
In the known cohort, independent old-origin and new-origin
sources must appear completely in both SQLite stores before actual #359 title
and reparent attempts. Each individual result must return completely to Preview,
including independent routing values, before the next attempted edit. Any
unsupported receive/transport failure remains FAIL; it is not expected loss.
The fixture does not manufacture a local conflict or waive a field difference
because a source export exists. A successful lossy old rewrite fails this oracle;
independent product conflict recovery needs its own actual receipt.

Unknown probes have separate bounded receipts with qualification HOLD. They
require successful known-neighbor sync before introducing the unknown source.
An unknown sync failure requires both its retained failed operation and the
public sync status with the exact unsupported-metadata cause, configured binding
and error state. Every preexisting business cell/type and the complete source
must remain unchanged. Dirty cleanup from 1 to 0 additionally requires an
independent post-attempt server acknowledgement with the exact original
ciphertext and nonce. New rows require independent pre-attempt server originals
and full payload/envelope comparison. These are actual partial known/native
effects, not an unknown business-loss allowance. Newly received structured basic
V1 rows expose the released omitted metadata defaults and need no legacy cipher
cache; supplied fields and unknown extensions still compare in full. An encrypted
row must retain exact wire bytes. A generic operation failure
alone is insufficient. Delivery presence is measured by a separate pre-seed
server readback; failed operations are never assumed to prove remote absence.
Metadata admission and unknown validation remain unchanged.

For the remote-pull probe, the existing sealed source may be supplied through the
shipped V1 PushReq envelope to the owned server. This action is explicitly labelled
SYNTHETIC_HISTORICAL_WIRE_SEED, not a native write. If native sync already supplied
the source, the probe performs independent readback instead. Before and after
the actual receiver sync, V1 pull independently verifies exact ciphertext, nonce,
routing values and authenticated original bytes. The receiver must retain the
entire payload, retain an exact product-exportable opaque original, or visibly
fail with original business values preserved. Actual native `sync-conflicts`
and both forms of `sync-history` are retained. A compatibility conflict requires
its original export; an opaque-history alternative requires `entry_unavailable`,
complete export and byte-exact `payload_json` plus all routing fields. The
artifact is closed, reopened and independently compared to the source. Opaque
history is labelled separately from an active record and a listed conflict.
These probes establish no native unknown-write capability. Same-store basic reads and an old basic PATCH
remain healthy controls. They do not imply that sync of unknown data succeeded.

Known and unknown local refusals are distinct from successful rich rewriting.
This is a separate compatibility capture, not a #409 privacy receipt. Rich
reference markers become public routing IDs of the actual referenced rows, so
their field map stays with the compatibility originals rather than the #409
canary manifest. Existing privacy modes, inventories and zero-marker assertions
remain unchanged. Do not use this capture to claim field-complete server privacy.
Complete #407 acceptance remains HOLD. Package/platform and #363 prerequisites,
the same-account post-rich service finding, diary/tombstone and wider supported
old-family qualification stay open.

## Bounded execution evidence

The corrected important specimen passed all seven local tests, without skips,
in 72.93 seconds. Actual #359 known title and parent PATCHes both returned 200
and passed complete payload equality. Unknown PATCHes both returned 400 with
the complete original database unchanged. Preview known/unknown conversion,
typed reader and cold reopen also passed.

Retained evidence: `target/native407-important-ce4db827-527c-465b-b8cc-96e69be4d092`.
Binary SHA-256:

* Old Runtime: `8510290dfa9fcb9904012bbb882163c8222cf040793d956c7e48372078d11ea7`
* Preview Runtime: `64ca28a02863d85b3d3c9331f80cac767fa3a1de25a304749353e3f0cbd886a2`
* p405create CLI: `b66aa6f4b6008fe771e9431492d11ad7c834cda8870d2302eb1c3fa46e0eeb3c`

The earlier owned-server run exited 1 on the first V2 unknown case at its first
old-origin sync, before rich edits. Captured Runtime error:
`unsupported_metadata: unknown metadata fields`. Its known specimen inherited
trivial importance with associations, causing unrelated metadata refusal; that
known receipt is superseded and supplies no positive rewrite evidence.
Capture: `target/mixed407-aca3fe51-e72b-4d10-8f31-cd0c49bda926`, with adjacent
`target/mixed407-current.log`.

The subsequent known replay used main's Runtime SHA-256
`8420ad8355cb641f52f07b97427bc28a59b58a631e928755e11dc3cf423a57b2`
from source `1067186`, the same old Runtime/CLI hashes above, and server revision
`fb370b2a49193db64d2530c9af9a2a3895fd231c`. All three transports completed four
actual old title/parent rewrites each, HTTP 200 with exact full-field comparison
after every return hop, plus old/Preview cold reopen checks. The three fresh-account
post-rich old-only service controls passed. Capture:
`target/mixed407-isolated-b9efaa21-d265-4270-ab86-a4c110323305` and
`target/mixed407-isolated.log`. That invocation later exited 1 on an overspecified
unknown whole-table freeze check; its known receipts remain independently valid.

The preceding `target/mixed407-cohorts-d1406781-3357-46f6-a234-39cf6d73d77e`
run retained the same-account post-rich old-only failure. Do not replace its
failed cell with the separate-account PASS or assert its cause without a receipt.

Unknown diagnostic captures retain the initial failed assumptions, including
partial native delivery despite a failed operation, known dirty cleanup/import,
the owner-scoped REST refusal, and ordinary opaque history outside the conflict
list. Their raw receipts are not rewritten. Final unknown results are reported
separately from successful known rewriting. No server lifecycle/configuration
action or production edit is part of this fixture.
