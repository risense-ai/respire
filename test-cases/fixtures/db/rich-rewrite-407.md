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
must retain the entire committed database. Preview cold restart likewise compares
the complete post-callback committed state, allowing intentional tested edits.

The reader additionally checks a pinned unmarked onememory Vault vector because
the actual #359 writer uses that shipped namespace. Marked rsrs remains covered
by the existing privacy vector. No new cryptographic construction is introduced.

## Main-owned mixed replay

After exclusive server handoff or in main's own run, use a fresh capture directory:

```powershell
node test-cases/fixtures/db/sync-359.mjs $env:RESPIRE_PRIVACY_359 18363 --preview $env:RESPIRE_PRIVACY_PREVIEW --privacy-cli $env:RESPIRE_PRIVACY_CLI --rich-rewrites --capture <fresh-capture-path>
```

The existing relay performs V2 batch, V1 batch and V1 single without a new server
implementation. Ordinary old-only and mixed controls remain separate. An extra
old-only pass follows the rich attempts. Independent old-origin and new-origin
sources must appear completely in both SQLite stores before actual #359 title
and reparent attempts. Each individual result must return completely to Preview,
including independent routing values, before the next attempted edit. Any
unsupported receive/transport failure remains FAIL; it is not expected loss.
The fixture does not manufacture a local conflict or waive a field difference
because a source export exists. A successful lossy old rewrite fails this oracle;
independent product conflict recovery needs its own actual receipt.

Known and unknown local refusals are distinct from successful rich rewriting.
This is a separate compatibility capture, not a #409 privacy receipt. Rich
reference markers become public routing IDs of the actual referenced rows, so
their field map stays with the compatibility originals rather than the #409
canary manifest. Existing privacy modes, inventories and zero-marker assertions
remain unchanged. Do not use this capture to claim field-complete server privacy.
Complete three-mode acceptance remains UNTESTED. Package/platform and #363
prerequisites stay open.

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
`target/mixed407-current.log`. The corrected important specimen has not been
replayed against the server. V1 rich paths, unknown remote recovery/refusal and
product conflict export remain unqualified. No server lifecycle action occurred;
the exclusive window was returned to main after child cleanup.
