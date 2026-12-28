"""Windows parent of one isolated storage test at a time."""
import ctypes as c
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import time

HERE = Path(__file__).resolve().parent
TARGET = Path("E:/respire-preview-targets/p395")
BUDGET = next(row for row in json.loads((HERE.parent / "perf/budgets.json").read_text())["platforms"]
              if row["os"] == "windows")
TEST = "transport::local::startup_schema::upgrade::rehearsal::synthetic_child"
CRASH = ("before-ddl", "mid-batch", "trigger-install", "version-write", "before-commit", "after-commit")


class Counters(c.Structure):
    _fields_ = [("size", c.c_uint32), ("faults", c.c_uint32), ("peak", c.c_size_t),
                ("rest", c.c_size_t * 7)]


def working_set(child):
    counters = Counters()
    counters.size = c.sizeof(counters)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    if not kernel.K32GetProcessMemoryInfo(c.c_void_p(int(child._handle)), c.byref(counters), counters.size):
        raise c.WinError(c.get_last_error())
    assert counters.peak > 0
    return counters.peak


def sizes(root):
    files = {}
    def walk_error(error):
        # The child removes temporary subdirectories while we sample disk usage.
        if not isinstance(error, FileNotFoundError) or Path(error.filename) == root:
            raise error

    for folder, _, names in os.walk(root, onerror=walk_error):
        for name in names:
            path = Path(folder) / name
            try:
                files[str(path.relative_to(root))] = path.stat().st_size
            except FileNotFoundError:
                continue  # SQLite unlinked a journal or renamed a pending backup.
    return files


def writer_probe(path, action):
    db = sqlite3.connect(path.as_uri() + "?mode=rw", uri=True, timeout=0)
    try:
        try:
            db.execute("BEGIN IMMEDIATE")
        except sqlite3.OperationalError as error:
            assert error.sqlite_errorcode == sqlite3.SQLITE_BUSY and action != "after-commit"
            return "SQLITE_BUSY"
        db.rollback()
        assert action == "after-commit", "migration lost writer exclusion"
        return "released"
    finally:
        db.close()


def run(binary, root, scope, action, rows, width, version, vector):
    env = dict(os.environ, HOME=str(root), USERPROFILE=str(root), RSRS_DATA_DIR=str(root),
               TMP=str(root), TEMP=str(root), SQLITE_TMPDIR=str(root), CARGO_TARGET_DIR=str(TARGET),
               PREVIEW_395_ACTION=action, PREVIEW_395_SCOPE=scope, PREVIEW_395_VECTOR=str(vector),
               PREVIEW_395_ROWS=str(rows), PREVIEW_395_WIDTH=str(width), PREVIEW_395_VERSION=str(version))
    marker = root / "boundary"
    elapsed = root / "elapsed"
    marker.unlink(missing_ok=True)
    elapsed.unlink(missing_ok=True)
    baseline = sum(sizes(root).values())
    peak = baseline
    breakdown = {}
    started = time.monotonic()
    command = [binary, "--ignored", "--exact", TEST, "--nocapture", "--test-threads=1"]
    with subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as child:
        try:
            while child.poll() is None:
                if time.monotonic() - started > 600:
                    raise TimeoutError(action)
                files = sizes(root)
                total = sum(files.values())
                if total > peak:
                    peak, breakdown = total, files
                if marker.exists() and marker.read_bytes():
                    assert action in CRASH and marker.read_text() == action
                    lock = writer_probe(root / "owner-only-installation" / (scope + ".db"), action)
                    child.kill()
                    child.wait(timeout=10)
                    assert child.returncode != 0
                    return {"terminated": action, "pid": child.pid, "writer": lock}
                if elapsed.exists() and elapsed.read_bytes():
                    rss = working_set(child)
                    break
                time.sleep(0.002)
            output = child.communicate(input=b"\n", timeout=15)[0].decode(errors="replace")
            assert child.returncode == 0 and "1 passed" in output, output
            if action == "seed":
                return
            assert action not in CRASH
            return {"migrationSeconds": float(elapsed.read_text()), "peakRssBytes": rss,
                    "additionalDiskBytes": peak - baseline, "baselineBytes": baseline,
                    "peakFiles": breakdown}
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
