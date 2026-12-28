# Preview #362 · M20.02 field and wire inventory

[Catalog and retention](catalog.md) and [payload and network paths](wire.md)
form one map. Storage owns the library, including per-space queues. Memory and
Review own business values. Sync owns captured versions and remote evidence.
The destination column names describe proposed logical slots for #368. Current
Runtime keeps business authority inside the sealed payload. This fixture adds
no Runtime schema or write path.

## Replay

Run at the inventory commit with #359 available in local Git history. The check
requires Python 3.10+, SQLite with table_xinfo, the Runtime Rust toolchain,
cached Cargo dependencies and preprovisioned native Core SDK dependencies.
On Windows with the standard ONNX supplier cache, run from the worktree root
in a disposable PowerShell process with an isolated HOME, USERPROFILE and
RSRS_DATA_DIR. Set CARGO_HOME and RUSTUP_HOME to the provisioned toolchain
locations before changing the home directory.

~~~powershell
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
py -3 -B test-cases/fixtures/db/inventory/verify.py
rustfmt --edition 2021 --check test-cases/fixtures/db/inventory/probe.rs
~~~

The Python entry point verifies the Runtime crates against
410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2 (#359). It creates a fresh temporary
Cargo project under this directory with Runtime's lockfile as resolution seed,
uses cargo run --offline, and gives the native process a dedicated target,
home, Windows profile and data directory. The published dev.17 input is
[the synthetic v0 database](../README.md) with SHA-256

a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d.

SQLite opens temporary copies of the published input. On one copy the probe
adds four nullable historical columns and opens it with #359 LocalStore to
check the retained columns and two conditional revision triggers after upgrade.
The common comparison uses an untouched copy and checks each sqlite_schema object by type,
name, owning table and SQL, normalizing CRLF to LF. Root pages are physical
allocation details. It compares ordered column names and nullability against
the ledger and separately executes diary and detached backup DDL in memory.
LocalStore::open creates v1, put_inner triggers capture and outgoing supplies
the operation. The synthetic body and nonce are inert strings. This exercises
storage and serde without keys. The probe compiles the private V1 PushReq
declaration and single-item constructor from remote.rs, then compares the emitted
JSON keys with the wire ledger. A second compiled copy renames id to local_title.
The native payload probe checks historical links,
missing defaults, null rejection, explicit metadata nulls, full text beyond the
head, unknown kind, comma tags and nested extension retention at the serde layer.

## Evidence and decision

- Owner · Codex on task/362-baseline, 2026-12-28, Windows 11 x64 build 26300,
  Python 3.12.10, SQLite reader 3.49.1 and Rust 1.95.0. Follow-up to
  1d215211027dc9df1188c83cc5c6456d2aedc365. The Runtime package version differs
  from #359 by dev.0 to dev.1. Runtime crate sources match.
- Expected · Marker 0 versus 1, identical normalized schema, exact field sets,
  one owner and lifetime per group, one destination per payload value, only
  allowed fields in upload shapes. Each deliberate mutation must fail.
- Observed · 24 tables including sqlite_sequence, 157 columns, 33 indexes,
  29 triggers, zero schema differences. Three auxiliary tables and 14 register
  shapes checked. All 19 PayloadV2 fields, ten metadata shapes, seven outer and
  sixteen skipped StoredMemory fields, 20 sync DTOs, 13 route bindings and 17
  HTTP source files accounted for. Zero unclassified inputs in these sets.
- Negative controls · Rejected missing column, missing retention owner, altered
  trigger body, extra payload field, duplicate destination, V1 batch projection,
  V1 single fallback projection and V2 blob projection. Each of four historical
  column omissions, both trigger omissions and the V1 serde rename also failed
  individually, for 15 rejected mutations. The ledger guards presence and structure. Reviewers judge whether
  the assigned owners and reasons are correct.
- Recovery · Discard the temporary project and rerun from a clean checkout of
  the inventory commit. The released fixture is read-only input. All pending
  operations in this check belong to a disposable synthetic database. Reverting
  the fixture commit removes only the inventory.
- Independent verdict · Pending a separate read-only replay. Hold #362 for that
  review. The route check inspects pinned adapter source, including both V1
  constructors and fallback. V1 PushReq and V2 PushRequest serialize locally.
  Preview e874564 supplies a separate #363 loopback for V1 batch, single
  fallback and V2 batch. Network capture, server persistence, legacy binary
  behavior, candidate conversion, performance and packaged qualification are
  UNTESTED by this inventory.

For independent replay, trace a long-body edit through capture, serialization
and the receipt. Trace HTTP idempotent replay through its own historical snapshot.
Check that the proposed slots cannot be derived from retained columns. Reject
any second editable payload, local projection in sync, loss of history ownership
or use of an unverified default as evidence of a missing value.
