"""Run after frozen_pending with #364 in CARGO_TARGET_DIR/oracle/db/oracle."""

import os
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys

ROOT = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "oracle"
ORACLE = ROOT / "db/oracle"
sys.path.insert(0, str(ORACLE))
import compare


def readonly(name):
    db = sqlite3.connect((ROOT / name).as_uri() + "?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    return db


class OriginalColumns:
    """Read the original ledger with the additive head and queue columns excluded."""

    def __init__(self, source, db):
        self.db = db
        self.columns = {
            table: ",".join(f'"{row[1]}"' for row in source.execute(f'PRAGMA table_info("{table}")'))
            for table in ("memories", "sync_outbox")
        }

    def execute(self, sql, *args):
        for table, columns in self.columns.items():
            if sql.startswith(f'SELECT * FROM "{table}"'):
                sql = sql.replace("*", columns, 1)
        return self.db.execute(sql, *args)


def check():
    compare.exercise(ROOT)
    with closing(readonly("source.db")) as source, closing(readonly("pending.db")) as converted:
        expected = compare.expected(ROOT, source)
        original = compare.decode((ROOT / "reads.json").read_text(encoding="utf8"))["pending"]
        snapshots = compare.decode((ROOT / "pending.json").read_text(encoding="utf8"))
        for (op, raw), frozen in zip(snapshots, original, strict=True):
            compare.require(op == frozen["operation"]["op_id"], "operation order")
            compare.require(json.dumps(raw, sort_keys=True) == json.dumps(frozen["raw"], sort_keys=True), op)

        with closing(sqlite3.connect(":memory:")) as target:
            target.row_factory = sqlite3.Row
            converted.backup(target)
            compare.require(target.execute("PRAGMA quick_check").fetchone()[0] == "ok", "integrity")
            compare.require(not list(target.execute("PRAGMA foreign_key_check")), "foreign keys")
            compare.require(not list(target.execute(
                "SELECT 1 FROM sync_outbox WHERE local_payload IS NOT NULL"
            )), "sealed payload duplication")
            # Frozen control supplies the unrelated heads. Actual decoded pending
            # snapshots were checked independently above, including absent keys.
            sql = (ORACLE / "control.sql").read_text(encoding="utf8")
            target.execute(sql, {"ascii": "x" * 501 + "tail", "unicode": "\u96ea" * 501 + "tail"})
            compare.compare(source, OriginalColumns(source, target), expected)
            print(f"Converted ledger and {len(snapshots)} ordered authenticated snapshots matched")


if __name__ == "__main__":
    check()
