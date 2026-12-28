"""Run Preview #395 against disposable Windows storage test processes."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile

from observe import BUDGET, CRASH, TARGET, run


def connect(path):
    return sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)


def snapshot(path):
    # Stock SQLite recovers the WAL before any candidate restart. Hash every typed
    # row in table scan order, including witnesses and sqlite_sequence.
    digest = hashlib.sha256()
    with closing(connect(path)) as db:
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        assert db.execute("PRAGMA foreign_key_check").fetchall() == []
        version = db.execute("PRAGMA user_version").fetchone()[0]
        schema = db.execute("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name").fetchall()
        digest.update(repr((version, schema)).encode())
        for kind, name, _, _ in schema:
            if kind != "table":
                continue
            digest.update(repr(name).encode())
            quoted = name.replace('"', '""')
            for row in db.execute(f'SELECT * FROM "{quoted}" NOT INDEXED'):
                digest.update(repr(row).encode())
        queue = db.execute("SELECT seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,"
                           "embedding_enc,updated_at,deleted FROM sync_outbox ORDER BY seq").fetchall()
        return version, digest.hexdigest(), queue


def check_projection(path, scope, rows, width, before, after):
    assert after[0] == 2 and after[2][:len(before[2])] == before[2]
    with closing(connect(path)) as db:
        values = db.execute("SELECT id,user,content FROM memories WHERE deleted=0 ORDER BY id")
        count = 0
        for index, (key, user, body) in enumerate(values):
            assert key == f"{scope}-{index:06}" and user == scope
            assert body == key.ljust(width, "X")
            count += 1
        assert count == rows
        if rows == 16:
            assert db.execute("SELECT id FROM memories WHERE deleted=1").fetchall() == [("empty",)]
            state = "pending" if scope == "bound" else "device_pending"
            order = (0, 0, 1) if scope == "beta" else (0, 1, 0)
            assert db.execute("SELECT id,state FROM sync_outbox ORDER BY seq").fetchall() == [
                (f"{scope}-{i:06}", state) for i in order]
            assert before[2][-1][4] == before[2][0][1]
            assert db.execute("SELECT count(*) FROM sync_outbox WHERE local_payload IS NOT NULL").fetchone() == (0,)
        else:
            assert not after[2]


def exercise(binary, root, action, version, vector, scope="bound", rows=16, width=128, wal=False):
    def invoke(step):
        return run(binary, root, scope, step, rows, width, version, vector)

    def backups():
        return sorted(path.parent.glob(path.name + ".bak-pre-v2-*"))

    path = root / "owner-only-installation" / (scope + ".db")
    if scope == "bound":
        invoke("seed")
    with closing(connect(path)) as keeper:
        if wal:
            keeper.execute("PRAGMA wal_autocheckpoint=0")
            keeper.execute("INSERT INTO meta VALUES('preview395','wal-only')")
            keeper.commit()
            assert Path(str(path) + "-wal").stat().st_size > 32
        before = snapshot(path)
        assert before[0] == version
        if action == "busy":
            keeper.execute("BEGIN IMMEDIATE")
        observed = invoke(action)
        if action == "busy":
            keeper.rollback()
    recovered = snapshot(path)
    committed = action in ("after-commit", "upgrade")
    assert len(backups()) == (0 if action in ("low", "busy") else 1)
    if committed:
        measured = observed if action == "upgrade" else None
    else:
        assert recovered == before, "original changed before retry"
        measured = invoke("upgrade")
    after = snapshot(path)
    if committed:
        assert recovered == after
    check_projection(path, scope, rows, width, before, after)
    if wal:
        with closing(connect(path)) as db:
            assert db.execute("SELECT value FROM meta WHERE key='preview395'").fetchall() == [("wal-only",)]
    retained = backups()
    assert len(retained) == (2 if not committed and action not in ("low", "busy") else 1)
    for backup in retained:
        assert snapshot(backup) == before, "backup differs from original"
    for _ in range(2):
        invoke("reopen")
        assert snapshot(path) == after and backups() == retained
    breaches = [key for key in ("migrationSeconds", "peakRssBytes", "additionalDiskBytes")
                if measured is not None and measured[key] > BUDGET[key]]
    return dict(action=action, scope=scope, rows=rows, width=width, version=version, vector=vector,
                wal=wal, source=before[1], recoveredVersion=recovered[0], current=after[1],
                verifiedBackups=len(retained), coldOpens=2, observation=observed,
                retry=None if committed else measured, breaches=breaches)


def cases():
    for version in (0, 1):
        for vector in range(8):
            yield dict(action="upgrade", version=version, vector=vector, wal=True)
        for action in (*CRASH, "low", "full", "busy"):
            yield dict(action=action, version=version, vector=7)
        for rows, width in [(0, 128), (1000, 128), (100000, 128), (100, 1048576)]:
            yield dict(action="upgrade", version=version, vector=7, rows=rows, width=width)


def device_cases(binary, root, action):
    # Observe each real database boundary with the other two stores present.
    # There is no Preview receipt publisher at the storage entry point.
    scopes = ("parent", "alpha", "beta")
    for scope in scopes:
        run(binary, root, scope, "seed", 16, 128, 1, 7)
    paths = {name: root / "owner-only-installation" / (name + ".db") for name in scopes}
    for scope in scopes:
        siblings = {path: snapshot(path) for name, path in paths.items() if name != scope}
        result = exercise(binary, root, action, 1, 7, scope)
        for path, original in siblings.items():
            assert snapshot(path) == original
        yield result


def main():
    if not __debug__ or os.name != "nt":
        raise RuntimeError("requires Windows and enabled Python assertions")
    binary = Path(sys.argv[1]).resolve(strict=True)
    assert binary.parent == TARGET / "debug/deps" and binary.match("respire_storage-*.exe")
    assert Path(os.environ["CARGO_TARGET_DIR"]) == TARGET
    assert shutil.disk_usage(TARGET).free > 8 * 1024**3
    evidence = Path(tempfile.mkdtemp(dir=TARGET, prefix="evidence-")) / "observations.jsonl"
    print(evidence, flush=True)
    failures = []
    with evidence.open("x", encoding="utf-8") as out:
        for case in cases():
            with tempfile.TemporaryDirectory(dir=TARGET) as root:
                result = exercise(binary, Path(root), **case)
                print(json.dumps(result), file=out, flush=True)
                print(case, result["breaches"], flush=True)
                if result["breaches"]:
                    failures.append(case)
        for action in ("before-commit", "after-commit"):
            with tempfile.TemporaryDirectory(dir=TARGET) as root:
                for result in device_cases(binary, Path(root), action):
                    print(json.dumps(result), file=out, flush=True)
                    print(action, result["scope"], result["breaches"], flush=True)
                    if result["breaches"]:
                        failures.append((action, result["scope"]))
    if failures:
        raise RuntimeError(f"#365 cap exceeded: {failures}")


if __name__ == "__main__":
    main()
