"""Run after frozen_heads with #364 (9c7d2ef) in CARGO_TARGET_DIR/oracle/db/oracle."""

from contextlib import closing
import os
from pathlib import Path
import sqlite3
import sys

ROOT = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "oracle"
sys.path.insert(0, str(ROOT / "db/oracle"))
import compare


def open_copy(name):
    db = sqlite3.connect((ROOT / name).as_uri() + "?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    return db


class Ledger:
    """Compare original columns while #364 checks the new authority separately."""

    def __init__(self, db, columns):
        self.db = db
        self.columns = columns

    def execute(self, sql, *args):
        if sql.startswith('SELECT * FROM "memories"'):
            sql = sql.replace("*", self.columns, 1)
        return self.db.execute(sql, *args)


def check(before, converted, version, heads):
    # Only the extension fixture gains contract 1 and its authenticated artifact.
    # The frozen comparator checks both fields on every head in control.
    columns = ",".join(
        row[1] for row in before.execute("PRAGMA table_info(memories)")
        if row[1] not in ("artifact", "memory_contract")
    )
    with closing(sqlite3.connect(":memory:")) as target:
        target.row_factory = sqlite3.Row
        converted.backup(target)
        compare.require(target.execute("PRAGMA user_version").fetchone()[0] == version, "version")
        compare.require(target.execute("PRAGMA quick_check").fetchone()[0] == "ok", "integrity")
        compare.require(not list(target.execute("PRAGMA foreign_key_check")), "foreign keys")
        definitions = "SELECT name,sql FROM sqlite_schema WHERE type IN ('trigger','index')"
        compare.require(set(before.execute(definitions)) <= set(target.execute(definitions)), "schema")
        target.execute("CREATE TABLE control AS SELECT id AS version,* FROM memories")
        compare.compare(Ledger(before, columns), Ledger(target, columns), heads)
        print(f"v{version}: {len(heads)} authenticated heads and original ledger matched")


with closing(open_copy("source.db")) as source:
    payloads = compare.expected(ROOT, source)
    # Pending versions remain in the exact SQL ledger. #392 owns their conversion.
    heads = {key: payloads[key] for key, in source.execute("SELECT id FROM memories")}
    for version, name in enumerate(["source-0.db", "source.db"]):
        with closing(open_copy(name)) as before, closing(open_copy(f"converted-{version}.db")) as db:
            check(before, db, version, heads)
