# Frozen SQLite 1.x schema witness

`respire-1x-synthetic.db` is a SQLite online backup of the empty library
initialized by the published Windows Runtime `v1.0.21-dev.17` in a disposable,
empty profile. No real installation, account, or user data was read.
The exact Runtime release source is
`risense-ai/respire-runtime@1d8a1bda4b6c43ec4df0dad8f4578908e13ba322`.
The Windows executable SHA-256 was
`ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a`.

The published binary created this schema with `PRAGMA user_version = 0`.
This is an observed application 1.x database, not a claim that the obsolete
SQLite engine itself was version 1.x. No artificial version was written into
the golden database. The baseline database contains no memories.

`node --test test-cases/fixtures/db/schema-fixture.test.mjs` checks its
pinned bytes, integrity, schema, and historical version without modifying it.
A full migration, backup and downgrade run must exercise Runtime on fresh
copies; a changed PRAGMA value alone is not proof of downgrade protection.
## Frozen #359 writer

Use a disposable checkout of `410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2`.
Copy [writer-359.rs](writer-359.rs) to `apps/runtime/crates/app/src/auth/writer_359.rs`
and append `#[cfg(test)] #[path = "writer_359.rs"] mod writer_359;` to the sibling
`runtime_library.rs`. This gives the test access to the shipped private constructor.
Build with `cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_app --lib --no-run`.
Run the resulting test binary with filter `writer_359_characterization` and isolated
HOME, USERPROFILE and RSRS_DATA_DIR. Require exactly one passing test.

Reparent preserves the original contract-zero kind spelling. A title edit normalizes
it, even when the ordered links and long body survive. Check this case explicitly
in mixed-client tests. An unsupported nested artifact field blocks both mutations.
The probe compares pending operations before and after reopening the database.
It tests the old library directly. Packaged-client sync requires a separate run.

### Two-device loopback replay

Start a disposable respire-server at revision `fb370b2a49193db64d2530c9af9a2a3895fd231c`
with an isolated PostgreSQL database, loopback binding and mail disabled. Run
`node test-cases/fixtures/db/sync-359.mjs <absolute-359-runtime-path> <server-port>`.
The test registers three synthetic accounts. Discard the test database afterward.

Each pair has independent Runtime roots and Vault v4 wrapping keys for a shared
synthetic library. A loopback relay returns 404 for unavailable capabilities and
batch push in the legacy cases. Require V2, V1 batch and V1 single to each carry
create, edit, reparent and delete across the pair. Check that a marker beyond
character 500 survives and stays out of request bodies. Server logs, backups and
the full field set require the separate #409 audit.

## Native storage upgrade and restore probe

`legacy-encrypted-row.json` is a byte-for-byte copy of
`apps/runtime/crates/app/src/fixtures/legacy-memory-v1/legacy_stored_memory.json`
from `risense-ai/respire@c276f31a2050e19a4a0e8d8e0d986498137f63ab`.
Its SHA-256 is
`9ff3d60ba6b9ce2649364cc0d87e83ab1bea504b25cb233da1f1df27667ca5c9`.
It uses a known synthetic key from an existing compatibility test.
It contains no user data. The row goes into a disposable copy of the golden.

Run `verify-runtime-upgrade.rs` as `src/main.rs` in an isolated Rust 2021
Cargo project. Add a path dependency named `respire_storage` on
`apps/runtime/crates/storage`. Define `respire_app_domain` as a dependency alias
for package `respire_app` at `apps/runtime/crates/app`. Also add `anyhow = "1"`,
`serde_json = "1"` and `rusqlite = { version = "0.32", features = ["bundled",
"functions", "backup"] }`. Configure that checkout's normal native build
dependencies. For an offline standalone harness, reuse Runtime's lockfile and
its vendored `tokenizers` patch with an absolute path. Pass the frozen database,
encrypted row JSON and a new test
directory that does not exist yet.

The probe enables Runtime's real SQLite witness functions, plants the synthetic
row in a disposable copy, and verifies the original encrypted data and SQLite
integrity through native upgrade and reopen. It then creates and verifies a
real Runtime application snapshot, rejects a wrong account/key, and performs
authenticated restore and completion. The probe checks sync isolation and exact
data and decrypted text after reopen. It also briefly sets an incompatible
synthetic live SQLite marker on the copy: application restore must refuse and
leave the live database bytes and snapshot inventory unchanged. That is the
application restore guard, not proof that a historical binary refuses launch.
The probes require published marker `0` before the migrating `LocalStore::open`
and the current legacy marker `1` afterward. The recovery probe restores marker
`1` after the deliberate incompatible-marker rejection test. The frozen source
database is never changed.

## Populated synthetic upgrade probe

Run `verify-runtime-populated.rs` using the same dependencies and three
arguments as above. It seeds a separate copy of the exact published schema,
before invoking the migrator. The two memory rows are synthetic; the pending
outbox is created by the actual SQLite triggers. Fixture-owned SQL seeds the
historical sealed review edit and ledger atomically; grant and query setup use
the Runtime storage APIs. Current product reviews use the structured record
writer. The added rows were not produced
by the previously published executable.

The Windows compatibility run recorded two memories, two pending operations,
one review, one grant, and one query. The selected persisted fields matched
exactly through upgrade and a second open. The portable snapshot contains both
memories but excludes the share grant by design and leaves the source intact.
The portable snapshot probe does not assert portable sync, review, or query
state. The snapshot copies and newly generated credential data stay disposable.

## Comprehensive dev.17-derived Golden

Run `python3 test-cases/fixtures/db/verify_comprehensive.py`. The reader verifies the fixture digest, regenerates a temporary copy from the two pinned inputs, compares every column of the seven populated tables and checks the released schema, 29 triggers, foreign keys, marker 0 and SQLite quick check. SQLite 3.53.1 additionally requires byte-identical regeneration. The released dev.17 constructor produced the empty parent. The deterministic recipe added the encrypted TEXT-ID memory, review, grant, query and skill run. The released insert triggers generated the pending outbox and creation audit using synthetic time and entropy. For an additional copy, pass the empty parent, row JSON and a fresh output path to `seed_comprehensive.py`.

The reader exercises SQLite only. Product preservation of this comprehensive fixture through startup remains unverified. The genuine marker transition on the historical v1.0.10 fixture has its own [Linux receipt](https://github.com/risense-ai/respire-resources/actions/runs/45775347998/job/139757554067).
