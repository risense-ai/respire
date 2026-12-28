# Actual Runtime process recovery rehearsal

Run from the repository root with Node 22.14 or newer. The fixture uses only
disposable owner-only profiles, synthetic factors and non-default loopback ports.
It never accesses an OS keyring. `preview-recovery-process.mjs` owns every Runtime
child it starts and waits for each child handle to close. Port 18363 is excluded.

## Native compiled executable

Supply independently identified Runtime and CLI executable paths, an absolute
receipt path and the Runtime source commit.

```powershell
node scripts/e2e/preview-recovery-process.mjs `
  E:/respire-preview-targets/psyncadmission/debug/rsrs-runtime.exe `
  E:/respire-preview-targets/psyncadmission/debug/rsrs.exe `
  E:/respire-preview-targets/psyncadmission/p411packaged/receipt.json `
  fc352632428795bbd3efd9e26ec64e4dc34678fb
```

The source argument labels Runtime provenance supplied by the operator. The
receipt hashes both executables and the harness. Its `.manifests.json` sidecar
preserves complete original, committed, detached and HOLD manifests with a pinned
hash. Compiled CI builds both from its checked-out
`GITHUB_SHA` before invoking the same rehearsal. A supplied receipt path retains
the disposable profiles and complete typed manifests for independent review.

The existing compiled matrix runs Linux x64, macOS arm64 and Windows x64.
`compiled-verdict.mjs` requires `PASS COMPILED PREVIEW PROCESS RECOVERY`.
The workflow retains the JSON receipt through its existing artifact service.

## Manifest-verified package

Download an actual workflow Runtime payload artifact into a test-owned directory.
Keep its `runtime-build-TARGET.json` beside its original archive. Supply the
expected source SHA independently from the chosen Actions run.

```powershell
node scripts/e2e/preview-recovery-package.mjs `
  E:/owned-artifacts/runtime-build-x86_64-pc-windows-msvc.json `
  EXPECTED_FULL_SOURCE_SHA `
  E:/owned-artifacts/rsrs.exe `
  E:/owned-evidence/packaged-recovery.json
```

The wrapper checks source, native host/architecture, protocol, complete archive
inventory, safe regular-file paths, every file size/hash and the Runtime binary
hash before launching the extracted Runtime. The package and manifest hashes
are retained in the identity receipt. `--identity-only` verifies the package
without executing recovery and records recovery as UNTESTED. The CLI remains a
separately supplied, hashed client executable.

## Required outcomes

1. Start the actual Runtime and unlock the synthetic legacy Golden fixture.
   Invoke the existing explicit HTTP migration endpoint.
2. Hold an external stock-SQLite read transaction in DELETE journal mode. Require
   a fully published pre-v2 backup with complete original schema/typed-row parity,
   an active writer proven by an independent `BEGIN IMMEDIATE` refusal, and the
   original generation still visible through the pinned reader. Kill only the
   owned Runtime child, join it, release the reader, and verify full rollback and
   the preserved backup. This observes an actual migration before its commit.
3. Restart through normal Runtime startup, unlock and finish migration. Require
   full legacy preservation. Create and edit a structured record, delete the
   original record, and retain exact pending identities, payload bytes and parent
   links. Create and restore a snapshot with the actual client-only CLI into a
   separate destination. Compare all schema objects and complete typed tables,
   accounting exactly for portable removal of grants and active-path authority.
   Require a keyless cold restart with identical committed state. Preserve the
   original legacy backup and a separately verified legacy evidence copy.
4. Independently add an unsupported legacy field. Require deliberate startup
   exit 2, unchanged source bytes/schema/session, and no alternate active database
   or conversion backup. Record HOLD.

A failed interrupted recovery remains FAIL. Independent complete/edit/restore
and unsupported-field cases still run to collect their own outcomes. The legacy
evidence copy exercises SQLite manifest parity. Product detached restore is
exercised against the upgraded snapshot.

## Initial Windows receipt

Own native Runtime built from `fc352632428795bbd3efd9e26ec64e4dc34678fb`
reached the external interruption boundary. The replacement Runtime then exited
2 with `Preview migration is pending` before publishing health. This preserves
a concrete normal-entrypoint recovery failure as a mandatory failing gate.
Independent completed-generation CRUD, pending ancestry, detached restore and
keyless restart passed. Unsupported-field admission produced HOLD.

Available Windows package artifact `runtime-windows-x64-payload-52131463499-1`
is from `67d1dac36606546f55dbfd42adc0036266a7c6ed`. Its 16-file manifest and
archive passed identity-only verification. Current-candidate packaged Windows,
Linux and macOS execution remains UNTESTED until matching payloads and native
hosts are available. Compiled jobs provide development-executable evidence.
They also pass the exact Cargo JSON output and real Core source-build receipt
to the existing native package producer in a private directory. The package
rehearsal independently verifies that archive and executes its extracted image.
The uploaded manifest, archive, recovery receipt, full manifests and separate
workflow provenance record retain the debug build profile explicitly. This
qualifies the privately packaged compiled image on each executed native host.
Release-profile packages require their own execution receipt.
The macOS arm64 job cancelled before acquiring a hosted runner supplies no
platform execution result. This rehearsal covers process death and SQLite
recovery. Filesystem power-loss durability requires separate evidence.
