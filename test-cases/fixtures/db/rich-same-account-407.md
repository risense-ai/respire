# #407 same-account first-sync diagnosis

**Native execution UNTESTED; qualification HOLD.** This opt-in cohort preserves
the earlier `mixed407-cohorts` failure and does not replace it with a separate
account's successful service control. Existing default known/unknown cohorts and
their refusal requirements are unchanged.

The existing `sync-359.mjs` relay runs `--rich-cohort same-account-gate` in its
three modes: V2 batch, V1 batch and V1 single. Each mode collects an old-rich
producer and a Preview-rich producer, each followed by a fresh #359 reader with
the default metadata gate off. Producer and reader share that cell's account,
URK and loopback address. The two cells use independent disposable accounts to
avoid contaminating each other's first snapshot; neither reader substitutes a
fresh account for its producer's account.

Preparation uses existing legacy/converted devices, synthetic source seeding,
native controlled-writers metadata configuration, sync operations and Golden
SQLite readers. No new server, crypto or production code is introduced. The
metadata declaration remains fixture-scoped, with no deployed-baseline claim.
The receiver is never enabled and performs no writes or second sync.

## Evidence and outcome

- The existing request trace gains diagnostic request IDs and cell/phase context.
  A separate `http/sync-responses.jsonl` retains exact response bytes, status,
  hashes and origin (`server`, `emulated_404`, `proxy_error`). The nested operation
  error status cannot be mistaken for an observed server HTTP status.
- Each producer must finish native sync through the selected push route. Before
  receiver launch, authenticated `/pull` bytes and decrypted originals are retained
  using the existing public fixture crypto helper. Keys/tokens are not exported.
- Before and after the first receiver sync, read-only SQLite transactions pin
  complete schema and typed tables to one generation. Full snapshots accompany
  per-table counts/hashes. All changed tables and added memory IDs remain visible.
- Every sync control response precedes its helper's assertions in
  `receiver-http.jsonl`. Terminal operation, detailed `/v1/sync/status`, default
  gate values and a redacted synthetic binding identity are retained.
- Evidence is written before outcome assertions. Every preexisting memory must
  remain typed-exact. Newly received rows require the independent server payload,
  full id/user/outer timestamp/deletion envelope and original ciphertext/nonce.
  Additions after a failed operation are recorded, not classified as data loss or
  silently waived. Other table changes remain available for review.
- Failed old-control setup or transport does not prevent the Preview cell or
  later modes from being attempted. Harness/collection failures aggregate and
  fail the invocation after summary publication. A completed collection can exit
  zero while recording six failed receiver operations; that means diagnostic
  collection completed, never compatibility PASS. Every receipt stays HOLD.

Cell directories contain source, writer sync, independent server original,
receiver before/after/result and binding artifacts. Top-level cell receipts and
`same-account-summary.json` are written once with exclusive creation.

## Frozen input preflight and replay

Offline inspection verified all 16 manifest entries inside the supplied Preview
archive, source `949e6914c53d8edcb056424f0aa655387f068bb9`:

| Input | SHA-256 |
| --- | --- |
| Preview raw image | 80fa2e3d3f59754c06587071ed960d2f2f2791859fb1bd20faa321000fdf169e |
| Preview complete archive | 1dc17f64b163feaf17bf783a11987b242122e81dd0cd4c8567d1a64fcdee4f82 |
| Original pre-cutover p405create metadata CLI | b66aa6f4b6008fe771e9431492d11ad7c834cda8870d2302eb1c3fa46e0eeb3c |
| Frozen 7b4bdda CLI (separate compatibility investigation) | 56526b2056d5e8bf453645600fb86ca063128f818787e263490feed275b1552f |
| Retained #359 development image | 8510290dfa9fcb9904012bbb882163c8222cf040793d956c7e48372078d11ea7 |
| Its adjacent DirectML.dll | 9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1 |

Preflight details are retained under `target/same-account-preflight/inventory.json`.
This observes the old development layout, not an invented release attestation.
The raw Preview asset alone has no adjacent sidecars: replay must use the complete
verified archive in an owned layout. Preserve its original inventory, and use a
byte-identical canonical `rsrs-runtime.exe` copy beside the sidecars when required
by the host CLI's process-name check. The existing managed-inventory fixture
copies adjacent native resources for its temporary metadata-maintenance image.

Only after independent source review, explicit server handoff and rechecking
these frozen identities, from the isolated worktree:

```powershell
$old = (Resolve-Path '../../legacy359/target/debug/rsrs-runtime.exe').Path
node test-cases/fixtures/db/sync-359.mjs $old 18363 `
  --preview <owned-complete-949e691-layout>/rsrs-runtime.exe `
  --privacy-cli E:/respire-preview-targets/p405create/debug/rsrs.exe `
  --rich-rewrites --rich-cohort same-account-gate --capture <fresh-receipt-root>
```

`--privacy-cli` performs metadata maintenance against the OLD Runtime before
conversion for both producer origins. It does not qualify a current host CLI.
The retained original rich receipt at
`E:/respire-preview-targets/candidate/rich407-6b5664e/known/receipt.json` pins
the p405create CLI and #359 Runtime hashes above. That CLI was rehashed unchanged.
The fixture records its explicit pre-cutover role and verifies the native enable
receipt's CLI/Runtime hashes against the supplied inputs. No CLI is selected by
version, retried with another image, or substituted automatically.

Main's privacycapture949-01 failure using current CLI 56526b20 with old Runtime
8510290 remains a separate unresolved compatibility case. Reusing the original
matching pre-cutover pair neither clears nor waives that failure. New six-cell
execution remains pending Bacon's root investigation and a fresh explicit lease;
the server lease is currently stopped/unassigned. No post-cutover host CLI runs
in this diagnostic: conversion and sync use the existing owned HTTP fixtures.
No server lifecycle/configuration action is part of this command.

Offline checks:

```powershell
node --test test-cases/fixtures/db/rich-same-account-407.test.mjs scripts/e2e/managed-runtime-fixture.test.mjs
```

The independent-WAL-commit test fails with the new read transaction removed and
passes with it restored. Its fail-first log is retained under
`target/same-account-preflight/snapshot-failfirst.log`. This verifies diagnostic
snapshot consistency, not native transport or a macOS execution gate.
