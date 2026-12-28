# Preview #365 performance freeze

Measured 2026-12-28 UTC+8 on branch task/365-baseline, base 1e29c111c8a3329825378a23211935a083e221b2. The tested Runtime crates and Client2 desktop tree match #359 (410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2). The application differences are version stamps.

The [#359 refresh fix](https://github.com/risense-ai/respire/pull/359) covers the 100 Hz owner tick. Every warm refresh and count lookup must perform zero I/O. Keep live authorization on every request. No migration or server qualification took place.

## Matched host and inputs

Windows 11 Pro for Workstations 10.0.26300 x64, Intel Core Ultra 7 255HX (20 logical processors), 100070776 KiB visible RAM, D: SOLIDIGM SSDPFKKW020X7, Rust 1.95.0, bundled SQLite 3.46.0. Cargo test profile, debug info disabled, SQLITE_ENABLE_STMT_SCANSTATUS enabled. No inference model or embedding worker. Use the same machine, settings, model state, seeds and warmup for comparison. Linux, macOS and other architectures are UNTESTED. Capture a matched #359 run there before candidate timing.

The eight JSON lines preserve ordered nanosecond samples, plans, fixture hashes, live payload and page accounting, and status observations. SHA-256 covers concatenated compact serde_json input objects before sealing. Status uses the concatenated fixed-width ID and timestamp pairs. Random nonces, operation IDs and database identity vary. The outbox digest covers every typed column in sequence order and is compared within each run only.

## Exact-ID writes

Seed a fresh file per size with synced, individually sealed 128-byte Context bodies. Commit the seed in one transaction. Time LocalStore::forget_memory_exact through commit, including edit_stamp, capture, revision and witness triggers. For run r = 0 through 5, offset i = 0 through 99, use ID perf- followed by six digits for i × (rows / 100) + r. Discard run 0 as warmup. Each measured write changes a distinct live row. Keep the same connection and WAL state across runs.

| Rows | p50 cap (ns) | p95 cap (ns) | Source (bytes) |
| ---: | ---: | ---: | ---: |
| 1,000 | 3,399,500 | 4,756,300 | 2,269,184 |
| 100,000 | 1,491,800 | 6,418,400 | 200,777,728 |

Use nearest ranks 50 and 95 of each 100. Compare the median of five candidate percentiles against the maximum of the corresponding five frozen values. Never pool samples or adjust limits after observing a candidate. After timing, trace a real additional write and replay its statements against an untouched ID inside a rolled-back transaction. Each unique indexed equality with one successful match visits exactly one target row. Check SQLite full-scan steps separately. This proof covers the two top-level statements, with no independent per-trigger loop counts. Reject full scans and extra visits unless an independent review demonstrates a fixed indexed lookup.

## Status and telemetry

The original strict whole-read diagnostic fails at both sizes. The separate scope-control.jsonl replay measures 100 empty transport::with_scope calls against 100 read_now calls with the same authorized scope and fixture. Both recorded [400, 0, 4100] at each size, giving zero additional snapshot I/O. The owner loop itself recorded [0, 0, 0]. Preserve both measurements and the original zero cap. Do not cache live authority or replace the historical samples. Reproduce with perf365_status. Measure candidate costs separately at #410.

Seed 1k then extend to 100k synthetic pending metadata rows with the same IDs. Publish through refresh and warm read_now once. Use 100 unchanged owner refresh/count pairs and 100 reads under an already authorized local scope. The Windows observer samples process read, write and other I/O operations in that order, subtracting an empty pipe handshake. These are process counters, not path-specific syscall counts. The cache measured [0, 0, 0]. Authenticated reads include verified_locked_profile canonicalization and current_bearers token-file checks. The strict gate rejects nonzero I/O. Preserve authorization and stale-generation rejection in any follow-up.

A changed generation returns 401. Epoch invalidation returns the exact allowlisted 503 body in windows.jsonl and increments only store_not_ready. Client2 observes A=9,10,10 then B=2, late A=20 and duplicate B=2. Both daily and pending counts progress from 0 to 1 to 3. Private fields stay out of persisted telemetry. Opt-out clears both counts and produces zero requests after explicit flush.

## Queue and capacity assumptions

Use 100 successive ASCII bodies on one ID, each with a distinct timestamp. Bound offline means a synthetic V2 epoch and no transport. At 1 MiB, outgoing refuses the first item with “exceeds server batch limit” before and after reopening. Zero batches or receipts. All 100 pending versions survive. The no-epoch control also has 100 legacy pending rows. #359 captures dirty edits even without binding. They are local evidence. Candidate unbound cloud operations must be zero. Binding eligibility and network behavior are UNTESTED here.

Separate 64 KiB edits produce 15 serialized V2 requests (maximum 923,574 bytes), each within min(1 MiB negotiated, 1 MiB existing) including framing. Supply ordered synthetic applied receipts, then run maintenance. Live outbox payload drops from 13,180,468 bytes to zero. SQLite retains 13,209,600 reusable bytes. Measure dbstat table payload separately from allocated main pages and the freelist. Peak is at the end of append-only capture. The large migration fixture instead uses 100 distinct synced IDs with 1 MiB bodies, 210,456,576 database bytes and no pending operations.

The same target capacity applies independently to Windows, Linux and macOS on each supported architecture. MiB means 1,048,576 bytes. These are predeclared ceilings for each fixture, including the empty, WAL, 1k, 100k and large migration cases. Native migration measurements belong to #395.

- Live queue capacity includes measured peak payload plus one readable copy of all bodies and metadata margin. Round 209,788,568 bytes + 100 MiB + 16 MiB up to 16 MiB units (320 MiB). Round 13,180,468 bytes + 6.25 MiB + 2 MiB up to 8 MiB units (24 MiB). Include all referenced copies. Eligible unreferenced payload after cleanup must be zero.
- Round the largest measured database (212,561,920 bytes) up to the next 64 MiB unit for a 256 MiB source allowance. Peak additional disk is 1,536 MiB for one online backup, two source equivalents of new pages, two for WAL or journal and one for temporary indexes. Peak process RSS is 512 MiB for a 256 MiB host working set plus one source allowance for SQLite, decoding and bounded batches.
- Wall time from preflight through verified commit is 300 seconds. Budget 100,000 rows at 500 rows/s plus 256 MiB at 4 MiB/s effective backup throughput, rounded up to a whole minute. These throughput and memory assumptions are target capacities.

## Replay

From the worktree root in a disposable PowerShell process with offline Cargo, ORT and Go dependencies provisioned, preserve the tool cache paths before redirecting the profile. Use a fresh target. The Go overlay keeps generated SDK code inside it. Windows status requires the Python 3 launcher.

~~~powershell
$env:CARGO_HOME = (Split-Path (Split-Path (Get-Command cargo).Source))
$env:RUSTUP_HOME = Join-Path $env:USERPROFILE '.rustup'
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
$env:GOPATH = go env GOPATH
$env:GOPROXY = 'off'
$env:CARGO_TARGET_DIR = "$pwd/target/p365"
$env:LIBSQLITE3_FLAGS = 'SQLITE_ENABLE_STMT_SCANSTATUS'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:USERPROFILE = $env:HOME = "$env:CARGO_TARGET_DIR/profile"
$env:RSRS_DATA_DIR = "$env:HOME/data"
$env:TMP = $env:TEMP = "$env:HOME/tmp"
New-Item -Force -ItemType Directory $env:TEMP,$env:RSRS_DATA_DIR | Out-Null
foreach ($case in 'perf365_writes','perf365_queue','perf365_status') {
  cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -j 6 -p respire_storage -p respire_commands --lib $case -- --ignored --nocapture --test-threads=1
  if ($LASTEXITCODE) { throw $case }
}
$gen = "$env:CARGO_TARGET_DIR/contract.generated.go"
$overlay = "$env:CARGO_TARGET_DIR/overlay.json"
$virtual = [IO.Path]::GetFullPath("$pwd/packages/runtime-sdk-go/contract.generated.go")
@{Replace=@{$virtual=$gen}} | ConvertTo-Json | Set-Content -Encoding utf8 $overlay
go -C packages/runtime-sdk-go tool oapi-codegen -config oapi-codegen.yaml -o $gen ../../contracts/runtime-api/openapi.yaml
if ($LASTEXITCODE) { throw 'SDK generation failed' }
go -C apps/client2 test "-overlay=$overlay" ./internal/desktop -run "^Test(Perf365UnavailableTelemetry|RuntimeHealthPhaseDeltas)$" -count=1 -v
if ($LASTEXITCODE) { throw 'telemetry failed' }
node --test test-cases/fixtures/db/perf/verify.test.mjs
node test-cases/fixtures/db/perf/verify.test.mjs --gate
~~~

The verifier recomputes the frozen limits from the checked-in records. The final command is the historical whole-request zero-I/O diagnostic and is expected to exit nonzero on this baseline. Per the accepted #365 baseline decision, the snapshot budget requires zero additional I/O over an identical live authority-only control. Keep current authorization checks and report their cost separately. Compare new PERF365 lines in a separate file and keep the original receipt immutable.
