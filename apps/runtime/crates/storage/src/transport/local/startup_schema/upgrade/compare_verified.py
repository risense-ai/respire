"""Run after frozen_upgrade and #364 replay.generate in CARGO_TARGET_DIR/oracle."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import sys

ROOT = Path(os.environ["CARGO_TARGET_DIR"]) / "oracle"
sys.path.insert(0, str(ROOT / "db/oracle"))
import compare


def read(name):
    db = sqlite3.connect((ROOT / name).as_uri() + "?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    return db


class OriginalColumns:
    def __init__(self, db, columns):
        self.db = db
        self.columns = columns

    def execute(self, sql, *args):
        for table, fields in self.columns.items():
            if sql.startswith(f'SELECT * FROM "{table}"'):
                sql = sql.replace("*", fields, 1)
        return self.db.execute(sql, *args)


with closing(read("source.db")) as source, closing(read("verified.db")) as verified:
    versions = compare.expected(ROOT, source)
    heads = {key: versions[key] for key, in source.execute("SELECT id FROM memories")}
    compare.require(verified.execute("PRAGMA user_version").fetchone()[0] == 2, "version")
    compare.require(verified.execute("PRAGMA quick_check").fetchone()[0] == "ok", "integrity")
    compare.require(not list(verified.execute("PRAGMA foreign_key_check")), "foreign keys")
    compare.require(not list(verified.execute(
        "SELECT 1 FROM sync_outbox WHERE local_payload IS NOT NULL")), "pending snapshot")
    links = {(key, target) for key, body in heads.items() for target in body["see_also"]}
    actual = {tuple(row) for row in verified.execute("SELECT source,target FROM memory_link_index")}
    compare.require(links == actual, "incoming links")
    # #364 checks authenticated contract and artifact on every head. Its SQL
    # ledger compares every other original column, including sealed operations.
    columns = {table: ",".join(row[1] for row in source.execute(f"PRAGMA table_info({table})")
                               if row[1] not in ("artifact", "memory_contract"))
               for table in ("memories", "sync_outbox")}
    with closing(sqlite3.connect(":memory:")) as target:
        target.row_factory = sqlite3.Row
        verified.backup(target)
        target.execute("DROP TABLE memory_link_index")
        target.execute("CREATE TABLE control AS SELECT id AS version,* FROM memories")
        compare.compare(OriginalColumns(source, columns), OriginalColumns(target, columns), heads)
    print(f"Verified v2: {len(heads)} heads, {len(versions)-len(heads)} pending, "
          f"{len(links)} links and original ledger matched")
