# #410 status draft measurements

This is a private, local Preview draft, not an integrated candidate verdict.
The direct prerequisite #405 was still open when read on 2026-12-28.
Rerun all affected evidence after its independent PASS and on the integrated
candidate. No integration, release, issue update or independent approval is
part of this draft.

## Change and ownership

The status publisher previously obtained owner identity with
`try_verified_owner_scope`, then entered `with_locked_library` again to read
the catalog. The new `try_verified_owner_library_scope` supplies identity and
the library through one existing verification callback. The nonblocking
identity fence and unavailable-versus-contended result remain intact.
Existing owner-only callers discard the library argument. Backup export and
import keep using the same verified-library helper.

The current session implementation clones the verified session and releases
its mutex before invoking the callback. This draft establishes no deadlock
claim. It removes duplicate verification during publication. Every request
still resolves current profile, owner, instance, generation, authority epoch
and bearer. Warm owner refresh still returns before filesystem or database
work. No authority cache, polling worker, schema change or fallback was added.
Neither `health.rs` nor `rpc_serve.rs` is changed.

## Reproduction

Use the environment setup in [the frozen replay](../README.md#replay), replacing
`CARGO_TARGET_DIR` with this worktree's `target/p410`, setting
`CARGO_INCREMENTAL=0`, and using `-j 4`. Preserve tool-cache paths before
redirecting `HOME`, `USERPROFILE`, `RSRS_DATA_DIR`, `TMP` and `TEMP` to the
synthetic target profile. The benchmark child creates a fresh synthetic
installation under that temporary directory for every invocation and removes
inherited bearer/address overrides. There is no network or credential-store
access in these fixtures.

```powershell
cargo clean --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands --target-dir $env:CARGO_TARGET_DIR
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -j 4 -p respire_commands --lib perf365_status -- --ignored --nocapture --test-threads=1
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -j 4 -p respire_commands --lib runtime_http::v1::light_snapshot::tests -- --nocapture --test-threads=1
node --test test-cases/fixtures/db/perf/p410-status/verify.test.mjs
node test-cases/fixtures/db/perf/p410-status/verify.test.mjs --control-as-candidate
node --test test-cases/fixtures/db/perf/verify.test.mjs
node test-cases/fixtures/db/perf/verify.test.mjs --gate
git diff --check
```

The control-as-candidate command must exit 1: both sizes reject duplicate
publication verification. The last Node command is the unchanged historical
whole-request diagnostic; its nonzero exit must remain visible. Neither
negative check replaces a snapshot budget. Receipt verification alone is not
a native replay.

Clean only the commands package in the verified isolated target before each
source-variant build. A saved-file restore preserved an older timestamp and
Cargo reused the control executable once. That replay was discarded; it is
not `current.jsonl`. The final restored source is rebuilt after the package
clean, with its binary hash recorded in `sources.json`.

## Environment and scope

Windows 11 Pro for Workstations 10.0.26300 x64; Intel Core Ultra 7 255HX,
20 logical processors; 100070776 KiB visible RAM; Rust 1.95.0
(59807616e 2026-04-14). These host properties match the frozen Windows host.
Use the same test profile, disabled debug info, SQLite scan-status flag,
metadata-only fixture, no model or embedding worker, seed order and warmup
as #365. Each size still measures 100 refresh/count pairs, 100 authority-only
calls and 100 authenticated reads. I/O arrays are process read/write/other
operation counts, with the empty observer handshake subtracted; they are
not path-specific filesystem syscall counts.

The tested parent is `db08852`; source identities and raw measurements are
recorded alongside this file. The frozen #359 receipts remain unchanged.

## Observed status measurements

`control.jsonl` restores only the publisher to the parent implementation,
retaining the same helper semantics, benchmark, host, parameters and checks.
`current.jsonl` uses the restored draft publisher.

| Rows | Original publication I/O | Draft publication I/O | Warm refresh/count I/O |
| ---: | --- | --- | --- |
| 1,000 | [26, 0, 414] | [14, 0, 296] | [0, 0, 0] |
| 100,000 | [6297, 0, 410] | [6285, 0, 292] | [0, 0, 0] |

Both sizes remove 12 read and 118 other operations per publication, with no
change to request authorization. Authenticated and authority-only readings
are both [1400, 0, 12200] per 100 calls in both publisher variants. Compared
with frozen [400, 0, 4100], this is an unresolved increase of 1000 read and
8100 other operations. Zero incremental snapshot I/O is not zero whole-request
I/O, and no cap was raised.

Both fixture hashes match #365. The native benchmark asserts revoked bearer
401, changed profile 503, account/instance/generation/authority-epoch mismatch
401, stale snapshot 503 with the exact allowlisted body and phase increment,
then successful republication of the expected count. The original-publisher
negative receipt fails the new publication-read regression check at both sizes.

The final forced commands-package rebuild completed in 2m 24s. Both focused
snapshot unit cases completed with zero failures; the ignored benchmark was
then run explicitly and completed in 95.51s with zero failures at both sizes.
The three new receipt/source checks and four frozen receipt checks completed
with zero failures. The original-publisher negative control exited 1, as did
the unchanged historical whole-request gate. Benchmark formatting and
`git diff --check` completed without errors. No issue-level verdict follows
from these checks. Other repository build warnings remain visible in the
local logs; no warning suppression or reduced assertion set was used.

## Remaining measurements and boundaries

- The strict zero whole-request gate remains unsatisfied. Current authority
  I/O must be investigated without caching authorization or reducing checks.
- This work owns status only. Matched five-by-100 write timings, scoped plans
  and row visits, separate 1 MiB offline growth and 64 KiB acknowledged cleanup,
  migration elapsed time/peak RSS/additional disk and compatibility review
  remain outside this local status measurement. No budget qualification is
  inferred from another worker's draft or from historical receipts.
- Client2 instance-counter switch, delta deduplication and telemetry opt-out
  require their own native replay. Scope rejection here does not substitute
  for those telemetry cases.
- The net-diff audit against #359, write/upload/retry/restore traces, removal
  of temporary adapters and compatibility justifications require the integrated
  candidate. This draft makes no zero-temporary-path or simplicity verdict.
- A real serving-binary HTTP E2E, keyless structured-profile replay, native
  Linux/macOS measurements, full suite and independent review are UNTESTED
  in this draft. The native Rust test executable exercises actual storage,
  identity, session and status code but is not packaged product qualification.
- Repeat on the exact integrated head after #405 PASS. Until then #410 and
  dependent gates stay open. Recover by reverting this focused local commit
  and replaying against the frozen receipt, preserving unrelated draft work.
