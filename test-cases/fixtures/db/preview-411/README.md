# Preview #411 recovery rehearsal

This harness connects the existing #395 test-only interruption boundary to the
App snapshot/recovery code and the actual CLI/Runtime snapshot harness. It adds
no production protocol or recovery machinery. Run only on disposable profiles.
It retains synthetic generations and typed manifests for independent inspection.

## Reproduce on Windows

From the isolated worktree based on `c08ab015b548e234eaebdd28cf393376ed1d1f57`:

```powershell
$env:CARGO_TARGET_DIR = 'E:/respire-preview-targets/psyncadmission'
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_app -p respire_storage --lib --no-run -j 4
```

Use the exact two test executable paths printed by Cargo. Supply provisioned
development Runtime and CLI executables; the harness never downloads packages.
The evidence directory must not already exist. For the observed executable names:

```powershell
py -3 -I apps/runtime/scripts/preview-recovery-rehearsal.py --storage-test E:/respire-preview-targets/psyncadmission/debug/deps/respire_storage-aafeca46c9b37038.exe --app-test E:/respire-preview-targets/psyncadmission/debug/deps/respire_app-d3aa878ae8563ac2.exe --runtime E:/respire-preview-targets/candidate/debug/rsrs-runtime.exe --cli E:/respire-preview-targets/psyncadmission/debug/rsrs.exe --target E:/respire-preview-targets/psyncadmission --evidence E:/respire-preview-targets/psyncadmission/receipts/p411/final
```

The App child test is
`snapshot::preview_recovery::rehearsal::synthetic_child`. The reused storage child
is `transport::local::startup_schema::upgrade::rehearsal::synthetic_child`.
Both are ignored in ordinary suites and require the isolated driver environment.
The driver is the stop owner: it terminates only its storage child at the
`before-commit` marker, requires SQLITE_BUSY from an independent writer probe,
and joins that handle. Existing Runtime contexts stop and join their own Runtime
handles even when an assertion fails. There is no process-name termination.
All HTTP is the owned Runtime's loopback API on ephemeral ports, never 15169.
There is no cloud server, account, model download, native keyring or live profile.

## Named checks and retained evidence

1. Seed the #395 v1/rsrs-v4 fixture: 16 full records, a bodyless tombstone and
   three possibly sent operations, including a child of an earlier operation.
2. Archive the legacy generation through App code and restore it to a separate
   destination. Stop conversion immediately before commit. Let stock SQLite
   recover; compare the entire original typed manifest and each retained backup.
3. Finish conversion, check the original queue's IDs, sealed bytes and ancestry,
   and reopen cold. Apply the unchanged Windows #365 conversion budgets.
4. Use `LocalStore::put_record` for an offline edit, create, edit of that create,
   and reversible deletion. Require four new unsealed captures and their original
   parent links. Retain the store handoff receipt and all original queue bytes.
5. Archive the upgraded generation separately and restore into another new
   destination. Compare every original table's schema, columns and typed values,
   including full bodies, tombstones, BLOBs, pending payloads, witness ancestry
   and all meta/receipt values. The archive adds only its authenticated challenge
   table. Snapshot image and detached bytes must match the manifest digest.
6. Verify incomplete reconciliation and an unsupported legacy column both HOLD.
   Keep the current database, later writes, unsupported copy and both retained
   originals unchanged. The verifier never switches the selected database path.
7. Reuse `preview-library-e2e.py`'s actual `--snapshots` entrypoint: CLI creation,
   committed WAL backup, full record comparison, separate restore receipt/path,
   existing/live/relative/missing/corrupt refusals, grant stripping, source
   readiness, offline SQLite read and fresh-profile export/import.

`receipt.json` records executable/source SHA-256 values, platform, timings, frozen
budget observations, child/Runtime PIDs, stop ownership and explicit limits.
The two source/restored JSON manifest pairs retain every compared typed value.
`actual-snapshots.log`, `legacy.log` and `complete.log` retain native outcomes.
The synthetic profile path is in the receipt and is retained for review.

## Acceptance limits

Windows **development binaries** are the first rehearsal receipt, not packaged
acceptance. Packaged Windows, Linux and macOS recovery remain **UNTESTED** until
the exact distributed artifacts are available and independently rehearsed on
their target hosts. This driver currently uses the Windows #395 observer only.

The interruption is at a native test-only storage boundary, not an external kill
of a distributed Runtime in mid-conversion. The #395 fixture does not publish
App active-space selection or claim handoff; that publication crash is UNTESTED.
The actual CLI snapshot cases independently verify their own serving profile.
This is one small v1/v4 bound fixture, not a replay of every #395 schema/Vault,
large-library, multi-space or resource cell. No cloud acknowledgment, remote
restore or delivery convergence is inferred. New native pending data cannot be
silently converted back to legacy envelopes: HOLD is the expected result.
Keep #411 and the release gate open; no rollout or active-path switch is authorized.

## First Windows development receipt

Observed on Windows 11 10.0.26300 with SQLite 3.49.1. The exact command above
passed in 12.125 s. Conversion took 0.1733018 s, peak RSS was 20,123,648 bytes,
and sampled additional disk was 451,312 bytes. As in #395, sampled disk is a
lower bound; this tiny fixture does not replace the full resource cohorts.
The actual CLI/Runtime snapshot cases took 10.578 s. All 24 legacy and 25
upgraded original tables matched their restored typed manifests. Four new
unsealed operations retained the original three operations unchanged.

| Executable | SHA-256 |
| --- | --- |
| Storage test | `cf73caddfe3780c93ad0a9b1e3757c266ec7f3217505bd5f2f108e53a9917267` |
| App test | `368a3b528f44067c0514f5ed86a14bda4d0d5732c95f021f4b9446a2e6d79af6` |
| Runtime development binary | `64ca28a02863d85b3d3c9331f80cac767fa3a1de25a304749353e3f0cbd886a2` |
| CLI development binary | `6a9d86a5182a881811e6eb664b2449bb57b8fa362b5548ae44a37be520471665` |

These hashes were equal before and after the run. The Runtime is a supplied
main-worker development build; its source provenance is not inferred from the
harness base. The App/Storage test executables were built in this worktree.
Receipt/log root: `E:/respire-preview-targets/psyncadmission/receipts/p411/final`.
Stop owner: driver PID 642364. Interrupted storage PID 636732, App child PIDs
641168/635928 and Runtime PIDs 625948/643028 were joined and independently
observed absent after completion. The synthetic profile was retained at
`E:/respire-preview-targets/psyncadmission/p411-waamapa_`.

The five existing `snapshot::preview_recovery::tests::` cases passed in 2.15 s
with isolated HOME/USERPROFILE/RSRS_DATA_DIR. `node scripts/verify.mjs` reported
94 passed, 1 skipped; `git diff --check` passed. No full Cargo suite was run.
