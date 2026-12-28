# Native multi-store publication and claim handoff

This extends the retained #411 archive chain with process interruption at the
existing App migration publication callbacks. The production journal, SQLite
conversion, claim verification and selection publication are used unchanged.
The fixture comes from `migration/preview_tests.rs`: Alice-bound parent, alpha
and beta, distinct names and records, beta active, one original pending effect
and committed write receipt per database. Synthetic credentials remain in the
terminated child process; restart supplies no factor or Runtime unlock.

## Reproduction

Build only the App test executable in the isolated worktree; no broad suite:

```powershell
$env:CARGO_TARGET_DIR = 'E:/respire-preview-targets/psyncadmission'
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_app --lib --no-run -j 4
```

Use Cargo's printed executable path. Supply the actual Runtime build and its
source label. Runtime SHA-256 `64ca28a02863d85b3d3c9331f80cac767fa3a1de25a304749353e3f0cbd886a2`
was identified by main as source `9b`; the abbreviated label below records
that attribution without inferring a full source SHA. Select a new evidence
directory on each replay:

```powershell
py -3 -I apps/runtime/scripts/preview-handoff-rehearsal.py --app-test E:/respire-preview-targets/psyncadmission/debug/deps/respire_app-d3aa878ae8563ac2.exe --runtime E:/respire-preview-targets/candidate/debug/rsrs-runtime.exe --runtime-source main-reported-source9b --target E:/respire-preview-targets/psyncadmission --evidence E:/respire-preview-targets/psyncadmission/receipts/p411/handoff-final
```

The ignored native test is
`migration::preview::tests::handoff_rehearsal::synthetic_child`.
Kepler owns the Python parent and all child/Runtime handles. The parent waits
for a native marker, captures the legacy typed manifests, then terminates only
its own child by handle at the requested publication callback. It joins every
process. Each child has isolated HOME/USERPROFILE and data/config/cache paths.
HTTP uses the owned Runtime, a fresh bearer and an ephemeral loopback port,
excluding 15169. There is no cloud service or native credential backend.

## Expected cases

| Boundary | Native stop location | Required result |
| --- | --- | --- |
| 0 | Before first store receipt | All SQLite generations committed; admission remains blocked |
| 1 | After first store receipt | Partial store receipts remain recoverable; no serving admission |
| 2 | After second store receipt | Partial store receipts remain recoverable; no serving admission |
| 3 | After third store receipt, before parent selection | No parent fallback or serving admission |
| 4 | After parent selection, before journal completion | Pending journal still blocks serving admission |

At each boundary, a new App process verifies pending admission and the actual
Runtime `serve` entrypoint exits before publishing an endpoint. A new App process
then calls normal `migrate_selected_preview` without unlock, reconstructs the
same generation, completes publication and reopens idempotently. It verifies
Alice, original aliases, beta active, exact selected database and full records.
Original sealed operation fields are unchanged, with only the documented child
`device_pending` delivery state. Legacy backups match every original schema
object and typed value. Every original write-receipt field and byte prefix is
retained while the plaintext item is added. Claim bytes and session hash remain
identical to their pre-conversion values.

The actual Runtime then starts normally with local readiness and returns beta's
full body. Alpha and parent record lookups return 404 in that selected scope.
Cold reads preserve all three current database manifests. At boundary 0, an
inactive alpha claim is deliberately corrupted: restart must refuse without
mutating any database, retain the pending journal and recover only after the
exact original claim is restored.

After completing boundary 4, corrupt the active beta claim separately. The
actual Runtime must exit before publishing an endpoint and preserve all three
database manifests. Restore the exact original claim and require a successful
normal startup. This separates active-claim refusal from pending-journal refusal.

`receipt.json` records all cases, process IDs, joins, timings, executable and
harness hashes, App Git source/dirty status, supplied Runtime source label and
the retained synthetic profile. Per-case logs and legacy/published manifests
remain under that profile. Earlier archive receipts and both corrected #411
oracles are preserved by this extension.

## Remaining evidence

These are native Windows development binaries. The actual Runtime is checked
before and after handoff, while interruption itself uses the existing native
App test callback. This is not a claim that a packaged Runtime was killed in
mid-publication. Packaged Windows, Linux and macOS remain UNTESTED until the
exact CI artifacts and target hosts are available. Multi-host cloud delivery
and power-loss persistence remain outside this local process-stop evidence.
