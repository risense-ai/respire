# Preview #395 Windows storage rehearsal

Draft only, 2026-12-28. Prerequisite #394 and independent verdict pending.
Rerun against the accepted prerequisite. This worktree used base
`9eab9a9a0ce1e9bd199890edd807055812456704` with the supplied unstaged
storage tree `b5118695cc62f07bd0669f848fd8ecb7db7a848e` and this test diff.
The harness commit depends on that overlay. The tested storage unit-test executable
had SHA-256 `c0d9ee9fe08a502c7c43f35bfa239d83b5b0fdc7af30237a96d3da2495cf525a`.

## Reproduction

Run in a disposable PowerShell process from this worktree with provisioned offline
Cargo and ORT caches, Windows x64 and CPython 3.12. Use the dedicated E: target.
The driver creates a fresh profile per case and retains JSONL in a new evidence
directory. The isolated test uses the actual storage transaction and backup.

~~~powershell
$python = Join-Path $env:LOCALAPPDATA 'Programs/Python/Python312/python.exe'
$env:CARGO_HOME = Split-Path (Split-Path (Get-Command cargo).Source)
$env:RUSTUP_HOME = Join-Path $env:USERPROFILE '.rustup'
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
$env:CARGO_TARGET_DIR = $root = 'E:/respire-preview-targets/p395'
$env:HOME = $env:USERPROFILE = "$root/profile"
$env:RSRS_DATA_DIR = "$root/profile/data"
$env:TEMP = $env:TMP = "$root/tmp"
New-Item -Force -ItemType Directory $env:TEMP,$env:RSRS_DATA_DIR | Out-Null
$env:CARGO_PROFILE_TEST_OPT_LEVEL = '2'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage --lib --no-run -j 4
if ($LASTEXITCODE) { throw 'storage build failed' }
$binary = (Get-Item "$root/debug/deps/respire_storage-*.exe").FullName
& $python -B test-cases/fixtures/db/preview-395/run.py $binary
if ($LASTEXITCODE) { throw 'rehearsal failed' }
~~~

## Coverage and recovery

- v0 starts from the published empty 1.x fixture. v1 uses the overlay's legacy
  LocalStore initializer. The size cohorts contain separately sealed 128-byte
  bodies or 100 distinct 1 MiB ASCII bodies. The WAL cohort holds a committed
  meta row outside the main file, 16 live rows, an empty tombstone and three
  possibly sent operations including a parent link. Each source version uses
  all eight golden Vault vectors in fixture order, v1–v4 for onememory then
  rsrs, with both marked and unmarked content in each database. Bound small
  cases use V1 on v0 and V2 with a synthetic epoch on v1.
- The parent waits for the exact boundary from its own dedicated child before
  terminating it by handle. Hooks exist only under cfg(test). Inject before
  record DDL, at the fourth memory update, after installing triggers before indexes,
  before version write, after version write before commit and after commit.
  Probe a competing BEGIN IMMEDIATE at each boundary. Require SQLITE_BUSY
  before commit and a successful acquisition and rollback after commit.
  Use SQLite recovery first. Compare the entire pre-commit snapshot before retry.
  After commit require v2 immediately. Check two new child opens without unlock,
  another conversion, queue drift or additional backup publication.
- Supply one byte below the backup estimate, hold a separate BEGIN IMMEDIATE,
  or cap the writer's max_page_count at its current page count after verified
  publication. Require insufficient space, SQLITE_BUSY and SQLITE_FULL respectively.
  Low space and contention leave zero published backups before retry. Interrupted
  pre-commit attempts and SQLITE_FULL retain the verified backup. Retry creates
  a second verified original in those cases.
- Python SQLite checks quick_check, foreign keys, version, ordered schema and
  typed table scans by SHA-256 within each run. Compare each retained backup
  with the original. Check generated bodies, scope, sealed queue bytes, IDs,
  order, ancestry and state directly. Source hashes vary with fresh nonces.
  For each side of commit the three co-resident device databases use distinct
  IDs and queues. Compare untouched siblings around each conversion. Beta has
  one deliberately omitted capture. Require one backfill and device_pending
  for all three operations in each device database.

## Measurements

Windows 11 Pro for Workstations 10.0.26300, Core Ultra 7 255HX, 20 logical CPUs,
100070776 KiB visible RAM, Rust 1.95.0, Python 3.12.10 with SQLite 3.49.1.
Read the Windows limits from [#365](../perf/budgets.json). Reject any completed
migration or retry above 300 seconds, 536870912 bytes peak working set or
1610612736 bytes additional disk. The Rust timer spans upgrade_preview including
preflight and commit. A separate parent reads the OS peak working set before
child exit. Disk measures the largest observed sum of logical file lengths in
the profile minus its initial size, including backup, database growth, WAL,
SHM, journals and visible temporary files. Sampling sleeps 2 ms between scans.
Short-lived or unlinked files may escape observation. The disk numbers are
sampled lower bounds. Killed attempts record the boundary, lock probe and PID. Timings exclude fixture generation and stock SQL
verification. No inference or network workers ran.

| Source version | Rows | Initial bytes | Seconds | Peak RSS bytes | Sampled extra bytes |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 0 | 270336 | 0.0692015 | 15802368 | 438808 |
| 0 | 1000 | 1552384 | 0.2189395 | 20357120 | 3107760 |
| 0 | 100000 | 127987712 | 17.3725601 | 21786624 | 265865616 |
| 0 | 100 × 1 MiB | 210427904 | 10.3320504 | 28991488 | 634940352 |
| 1 | 0 | 270336 | 0.074147 | 15962112 | 438808 |
| 1 | 1000 | 1552384 | 0.2260108 | 20504576 | 3107760 |
| 1 | 100000 | 127987712 | 16.7712876 | 21774336 | 265865616 |
| 1 | 100 × 1 MiB | 210427904 | 9.1920261 | 29085696 | 634940352 |

[Windows observations](windows.jsonl) record 48 cases with 96 cold opens and
63 verified originals. All 13 pre-commit writer probes returned SQLITE_BUSY
and recovered the source. Five post-commit probes acquired the writer lock
and recovered v2. Both schema versions rejected a low budget, a competing
writer and synthetic exhaustion. All 19 retries started from an unchanged
source digest. Across 43 measured upgrades and retries the observed maxima
were 17.3725601 seconds, 34160640 bytes peak RSS and 634940352 sampled extra
bytes. The driver reported zero measured cap breaches.

The adjacent `& $binary 'startup_schema::upgrade::tests::' --test-threads=1`
run recorded eight successful tests and one ignored frozen #364 replay.

## Limits and outstanding evidence

- The tested #394 boundary has no Preview caller that publishes active-space
  receipts or selection. The receipt callback is empty and no App receipts are
  seeded. Receipt and selection publication crashes, alias and claim verification,
  active beta recovery, parent fallback prevention, worker gating and actual
  cross-space delivery remain UNTESTED. Separate database commits can leave
  mixed versions on disk. The storage observations cannot establish safe admission
  of that set. No recovery layer was added.
- The queue represents interrupted delivery through intact sealed pending work.
  No service received those operations. Beta's missing capture is synthetic.
  The stock SQL checks cover this generator. Frozen #359 writer provenance for
  v1, full #364 business parity, App startup, distribution builds, Linux and
  macOS remain UNTESTED. The [newer #394 draft](https://github.com/risense-ai/respire/issues/394#issuecomment-8141812576)
  changes receipt parity and requires a separate rerun after prerequisite review.
- Initial harness iterations exposed Rust's large formatting-width limit, a
  resource lookup on an interrupted attempt and an incorrect expectation for
  sealed local_payload. The recorded run uses explicit body padding, measures
  completed attempts and requires sealed legacy payloads to stay null in that
  column while retaining their original encrypted tuples.
