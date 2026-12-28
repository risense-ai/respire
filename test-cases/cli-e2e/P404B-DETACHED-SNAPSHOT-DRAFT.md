# Preview #404b detached snapshot CLI draft

This is local parallel-worktree evidence, not an integration, approval or task
verdict. The prerequisite gate remains open. Rerun affected checks after #399
receives independent PASS evidence and against the eventual integration head.
No push, merge, issue update or release is included.

## Identity and scope

- Date: 2026-12-28; Windows x64; Rust 1.95.0; Python 3.12; stock SQLite 3.49.1.
- Branch: `task/p404b`; parent: `cf4ca7dbd91cf8e7e77ca61df6a9a1003754e1c0`.
  The containing commit identifies the tested implementation and this receipt.
- Owner: implementing Codex worker; independent reviewer: pending.
- Scope: CLI and Runtime command definitions, Runtime dispatch/admission,
  `apps/runtime/scripts/preview-library-e2e.py`, and CLI instructions.
- Runtime continues to own SQLite and all supported writes. This adds no archive
  format or importer: it exposes the existing native detached-recovery service.

## Reproduction

Run from this worktree. `ORT_LIB_PATH` names the existing local supplier cache
containing the pinned ONNX Runtime library. Explicit DirectML linkage is needed
for this offline Windows build; no dependency download was performed.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target/p404b'
$env:ORT_LIB_PATH = 'C:/Users/tb16p/AppData/Local/ort.pyke.io/dfbin/x86_64-pc-windows-msvc/f7c654b3729cb9e5ad2a36a0c38e5b48e63bf4eed22968931aed33a0ad0b527d'
cargo rustc --locked --offline --manifest-path apps/runtime/Cargo.toml -p respire_runtime --bin rsrs-runtime -- -l DirectML
$env:CARGO_INCREMENTAL = '0'
cargo build --locked --offline --manifest-path apps/cli/Cargo.toml --bin rsrs
$env:TEMP = Join-Path $PWD 'target/p404b/scratch'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force -Path $env:TEMP | Out-Null
py -3.12 -I -B apps/runtime/scripts/preview-library-e2e.py target/p404b/debug/rsrs-runtime.exe --cli target/p404b/debug/rsrs.exe --snapshots
git diff --check
```

The harness gives children synthetic HOME, USERPROFILE, RSRS_DATA_DIR and config
directories, strips inherited application credentials/settings, disables autosync,
and starts an owned Runtime on an ephemeral loopback port. Every CLI subprocess
uses `--client-only` after checking endpoint PID, authenticated health PID and
profile identity. Owned processes are stopped and joined, and temporary profiles
are removed even on failure. No production profile or live credential is used.

Initial build attempts encountered missing native linkage and disk exhaustion.
The final build used the command above after Cargo package-scoped cleanup of
`respire` in this isolated target. Existing compiler warnings remain.

## Observed results

Final real-binary replay completed with these output lines:

```text
CLI snapshot create ok
CLI snapshot list ok
CLI snapshot restore-detached ok
CLI export ok
CLI import ok
SQLite active 1 outbox 0
Verified detached snapshot and offline import with SQLite 3.49.1
```

Assertions compare all ten `memory_entries` columns against independently
constructed expected tuples using stock SQLite `mode=ro`. The synthetic Unicode
body extends beyond 500 characters. A pinned reader preserves the old empty
snapshot while the committed write remains in WAL; the named backup contains
the new complete row. Listing matches its manifest and SHA-256.

Recovery writes only `detached.db` into a new offline directory. Its bytes equal
the original snapshot. Later live edits remain visible and the original live
grant remains intact. The portable image contains neither the grant token/hash
nor the synthetic Runtime bearer. Recovered grants are empty. The source and
import destination report unbound readiness, zero outbox rows and no session
file. Import remaps the ID and preserves all other expected view values.

Five refusal cases were observed: occupied destination, active profile directory,
relative destination, missing snapshot, and truncated snapshot. Failed recovery
leaves no new destination and preserves the prior recovered image and live edit.
The synthetic snapshot truncation is undone in `finally`.

Regression replay temporarily removed only `RestoreDetached` admission from
Runtime's executor. The same real-binary scenario stopped with
`AssertionError: snapshot restore-detached exit 2`. Source bytes were restored
in `finally`; Runtime was rebuilt and the complete scenario rerun successfully.
Local logs: `target/p404b/{runtime-build,cli-build,snapshot-e2e,regression-e2e}.log`.

Supplemental runs reused the existing worktree app test executable, whose app
sources are unchanged by this draft. Each filter ran exactly one test with zero
failures, on synthetic profiles and with `--test-threads=1`:

- `native_snapshot_preserves_wal_and_restores_only_detached`
- `preview_portable_wal_and_offline_import`
- `copy_lanes_keep_same_sqlite_state_but_only_rollback_retains_grants`

These additionally check owner/source rejection, detached pending-history
preservation and exact private rollback grant retention. They are supplemental
cached-test evidence, not a fresh test-harness build for this commit.

## Executable SHA-256

| Executable | SHA-256 |
| --- | --- |
| `target/p404b/debug/rsrs-runtime.exe` | `6e6c7e3f2fffc44abff7fa8bb51115abdbfaa47f59f63083edd249d0560a0f5a` |
| `target/p404b/debug/rsrs.exe` | `d196e2f57bf54e1c3bb527af35d2ea707a0004a613a9fe201e0e898a0b1e2918` |
| `target/p404b/debug/deps/respire_app-dd7d5951d258bb3e.exe` | `0f683976931b8941121977e66667ff1f13a13a9f156700ede2ef6a77fe21d304` |

## Limitations

Linux/macOS, packaged distribution, live cloud compatibility, independent review
and prerequisite qualification are UNTESTED here. The full repository suite was
not run because this work was restricted to targeted checks. Local observations
do not close #404 or qualify integration. The original snapshot and upgraded
source remain separate generations; this command never switches active paths.
