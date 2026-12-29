# Offline semantic oracle (#364)

Run from the repository root with Python 3.10+, SQLite with JSON support,
Git, tar, the Runtime toolchain and cached locked dependencies. Set
`ORT_LIB_PATH` to the absolute directory of the matching native ONNX Runtime.
On Windows set `RSRS_WINML_PACKAGE` to the cached WinML 2.4.89 NuGet file.
The frozen SDK verifies its digest. Downloads are disabled.

```powershell
py -3 -B test-cases/fixtures/db/oracle/replay.py
```

Each run extracts #359 (`410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2`)
under this directory's ignored `target/`. Only the build cache persists.
The pinned [writer](../writer-359.rs) checks edits, reparenting, rejected
writes and restart before capture. The frozen engine returns typed reads.
SessionKeys authenticates the four heads and both pending bodies. Source
SQL checks the envelopes and operation lineage.

The comparator, capture and control come from `task/p364` at `9c7d2ef`.
Stock SQLite builds the structured control in memory from fixture literals
and legacy columns. The expected reader supplies missing defaults separately.
The extension has contract 0 and NULL artifact in legacy SQL but contract 1
and an artifact in the body. The split row has divergent owners and clocks.

Expect 4 heads, 2 pending versions and 24 original tables. Each of 17 SQL
mutations must affect one row and fail for its expected reason. Rollback
must restore a clean match. Run twice to check fresh captures.

See the [independent replay](../baseline-audit.md) for results. These checks
qualify the oracle itself. Conversion of a real candidate requires a separate
replay against that candidate. #363 remains a prerequisite.
