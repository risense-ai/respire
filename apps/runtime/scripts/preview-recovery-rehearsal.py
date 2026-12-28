"""#411 owned Windows dev-binary rehearsal; packaged/platform acceptance stays open."""
import argparse
import base64
from contextlib import closing, contextmanager, redirect_stdout, redirect_stderr
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import sqlite3
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[3]
TEST = "snapshot::preview_recovery::rehearsal::synthetic_child"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def local_path(value):
    # Rust canonicalizes owned Windows drive paths with the extended prefix;
    # SQLite's file: URI parser does not accept that prefix as an authority.
    return Path(str(value).removeprefix("\\\\?\\"))


def typed(value):
    if isinstance(value, bytes):
        return {"blobBase64": base64.b64encode(value).decode()}
    return {"type": type(value).__name__, "value": value}


def manifest(path):
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        assert not db.execute("PRAGMA foreign_key_check").fetchall()
        tables = {}
        for name, sql in db.execute("SELECT name,sql FROM sqlite_schema WHERE type='table' ORDER BY name"):
            quoted = '"' + name.replace('"', '""') + '"'
            rows = [list(map(typed, row)) for row in db.execute(f"SELECT * FROM {quoted} NOT INDEXED")]
            tables[name] = dict(sql=sql, columns=[row[1] for row in db.execute(f"PRAGMA table_info({quoted})")],
                                rows=sorted(rows, key=lambda row: json.dumps(row, sort_keys=True)))
        schema = [list(row) for row in db.execute(
            "SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name")]
        return dict(version=db.execute("PRAGMA user_version").fetchone()[0], schema=schema, tables=tables)


def save(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")


def run_child(binary, action, profile, target, evidence, receipt):
    env = dict(os.environ, HOME=str(profile), USERPROFILE=str(profile), RSRS_DATA_DIR=str(profile),
               CARGO_TARGET_DIR=str(target), TMP=str(profile), TEMP=str(profile), SQLITE_TMPDIR=str(profile),
               PREVIEW_411_ACTION=action, RSRS_NO_AUTOSYNC="1", RSRS_CORE_TEST_MODE="1")
    command = [str(binary), "--ignored", "--exact", TEST, "--nocapture", "--test-threads=1"]
    started = time.monotonic()
    with (evidence / (action + ".log")).open("wb") as log:
        child = subprocess.Popen(command, cwd=profile, env=env, stdin=subprocess.DEVNULL,
                                 stdout=log, stderr=subprocess.STDOUT)
        try:
            code = child.wait(timeout=120)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=10)
        receipt["steps"].append(dict(name=action, command=command, pid=child.pid, exit=child.returncode,
                                     seconds=time.monotonic() - started, stoppedAndJoined=True))
    assert code == 0, f"{action} failed; see {evidence / (action + '.log')}"
    assert "1 passed" in (evidence / (action + ".log")).read_text(errors="replace")


def compare_generation(report, evidence, label):
    source, image, detached = map(local_path, (report["stagedSource"], report["image"], report["detached"]))
    expected, actual = manifest(source), manifest(detached)
    assert actual["version"] == expected["version"]
    assert [row for row in actual["schema"] if row[:2] != ["table", "snapshot_key_check"]] == expected["schema"], (
        label, "source schema objects changed")
    # The authenticated archive adds its own challenge; all original table
    # schemas, columns and typed values must match, including raw queue bytes.
    assert set(actual["tables"]) == set(expected["tables"]) | {"snapshot_key_check"}
    for table, rows in expected["tables"].items():
        assert actual["tables"][table] == rows, (label, table)
    assert image.read_bytes() == detached.read_bytes()
    assert digest(detached) == report["manifest"]["database_sha256"]
    save(evidence / (label + "-source-manifest.json"), expected)
    save(evidence / (label + "-restored-manifest.json"), actual)
    return dict(generation=label, imageSha256=digest(image), archiveSha256=digest(local_path(report["archive"])),
                detachedSha256=digest(detached), tables=len(expected["tables"]), fullTypedValuesEqual=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("storage-test", "app-test", "runtime", "cli", "target", "evidence"):
        parser.add_argument("--" + name, required=True, type=Path)
    args = parser.parse_args()
    assert sys.platform == "win32", "Windows observer only; other platforms UNTESTED"
    paths = {name: value.resolve(strict=True) for name, value in vars(args).items() if name != "evidence"}
    evidence = args.evidence.resolve()
    evidence.mkdir(parents=True, exist_ok=False)
    profile = Path(tempfile.mkdtemp(prefix="p411-", dir=paths["target"])).resolve()
    binaries = {name: dict(path=str(paths[name]), sha256=digest(paths[name]))
                for name in ("storage_test", "app_test", "runtime", "cli")}
    receipt = dict(sourceBase="c08ab015b548e234eaebdd28cf393376ed1d1f57", platform=platform.platform(),
                   stopOwner=dict(name="preview-recovery-rehearsal.py", pid=os.getpid()), profile=str(profile),
                   binaries=binaries, steps=[], result="INCOMPLETE", packaged="UNTESTED: dev binaries only",
                   otherPlatforms="UNTESTED: no Linux/macOS artifact or host exercised",
                   activeSpacePublication="UNTESTED: #395 storage fixture has no active-space publisher")
    receipt["harnessSources"] = {str(path.relative_to(ROOT)): digest(path) for path in (
        Path(__file__).resolve(), ROOT / "apps/runtime/scripts/preview-library-e2e.py",
        ROOT / "test-cases/fixtures/db/preview-395/run.py", ROOT / "test-cases/fixtures/db/preview-395/observe.py",
        ROOT / "apps/runtime/crates/app/src/snapshot/preview_recovery/rehearsal.rs")}
    started = time.monotonic()
    try:
        fixtures = ROOT / "test-cases/fixtures/db/preview-395"
        observer = load("observe", fixtures / "observe.py")
        observer.TARGET = paths["target"]
        prior = load("preview_395", fixtures / "run.py")

        def storage(action):
            start = time.monotonic()
            result = observer.run(str(paths["storage_test"]), profile, "bound", action, 16, 128, 1, 7)
            receipt["steps"].append(dict(name="storage-" + action,
                command=[str(paths["storage_test"]), "--ignored", "--exact", observer.TEST,
                         "--nocapture", "--test-threads=1"], action=action,
                seconds=time.monotonic() - start, observation=result, stoppedAndJoined=True))
            return result

        storage("seed")
        database = profile / "owner-only-installation/bound.db"
        original = prior.snapshot(database)
        save(evidence / "pre-conversion.json", manifest(database))
        run_child(paths["app_test"], "legacy", profile, paths["target"], evidence, receipt)
        assert prior.snapshot(database) == original, "legacy archival changed source"
        retained = storage("before-commit")
        assert retained["terminated"] == "before-commit" and retained["writer"] == "SQLITE_BUSY"
        assert prior.snapshot(database) == original, "SQLite recovery changed interrupted generation"
        backups = list(database.parent.glob(database.name + ".bak-pre-v2-*"))
        assert backups and all(prior.snapshot(path) == original for path in backups)
        observed = storage("upgrade")
        assert all(observed[key] <= observer.BUDGET[key] for key in
                   ("migrationSeconds", "peakRssBytes", "additionalDiskBytes")), "#365 frozen conversion cap breached"
        upgraded = prior.snapshot(database)
        prior.check_projection(database, "bound", 16, 128, original, upgraded)
        storage("reopen")
        assert prior.snapshot(database) == upgraded, "cold reopen changed converted generation"
        before_offline = manifest(database)
        save(evidence / "completed-conversion.json", before_offline)
        run_child(paths["app_test"], "complete", profile, paths["target"], evidence, receipt)
        legacy = json.loads((profile / "legacy.json").read_bytes())
        completed = json.loads((profile / "complete.json").read_bytes())
        assert manifest(local_path(legacy["stagedSource"])) == json.loads((evidence / "pre-conversion.json").read_bytes())
        assert manifest(local_path(completed["upgraded"]["stagedSource"])) == manifest(database)
        receipt["generations"] = [compare_generation(legacy, evidence, "legacy"),
                                   compare_generation(completed["upgraded"], evidence, "upgraded")]
        after = manifest(database)
        queue = after["tables"]["sync_outbox"]
        old_queue = before_offline["tables"]["sync_outbox"]
        assert queue["rows"][:len(old_queue["rows"])] == old_queue["rows"], "original pending bytes drifted"
        assert len(queue["rows"]) == len(old_queue["rows"]) + 4
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
            operations = db.execute("SELECT op_id,id,parent_op_id,state,local_payload,deleted,updated_at FROM sync_outbox ORDER BY seq").fetchall()
            assert len({row[0] for row in operations}) == len(operations)
            old_parents = {row[1]: row[0] for row in operations[:-4]}
            expected = [("bound-000000", old_parents["bound-000000"], "offline edit Ω" * 257, 0, "01"),
                        ("offline-created", None, "offline create Ω" * 257, 0, "01"),
                        ("offline-created", operations[-3][0], "offline create then edit Ω" * 257, 0, "02"),
                        ("bound-000001", old_parents["bound-000001"], "bound-000001".ljust(128, "X"), 1, "03")]
            for operation, (ident, parent, body, deleted, second) in zip(operations[-4:], expected):
                stamp = "2026-12-28T00:00:" + second + "Z"
                assert (operation[1], operation[2], operation[3], operation[5], operation[6]) == (
                    ident, parent, "unsealed", deleted, stamp), "pending identity/parent/tombstone/clock mismatch"
                payload = json.loads(operation[4])
                assert payload["content"] == body and payload["updated_at"] == stamp, "pending version lost"
            assert db.execute("SELECT deleted,content FROM memories WHERE id='bound-000001'").fetchone()[0] == 1
            assert db.execute("SELECT content FROM memories WHERE id='offline-created'").fetchone()[0] == "offline create then edit Ω" * 257
            assert db.execute("SELECT content FROM memories WHERE id='bound-000000'").fetchone()[0] == "offline edit Ω" * 257
            assert db.execute("SELECT value FROM meta WHERE key='preview.store.scope.v1'").fetchone(), "missing store receipt"
        assert all(prior.snapshot(local_path(path)) == original for path in completed["originals"])
        assert completed["unsupportedHold"] and completed["incompleteHold"]
        receipt["hold"] = completed

        # Reuse the real CLI/Runtime harness and its refusal/byte/receipt checks.
        harness = ROOT / "apps/runtime/scripts/preview-library-e2e.py"
        actual = load("preview_library", harness)
        original_runtime = actual.runtime
        receipt["snapshotProcesses"] = []

        @contextmanager
        def owned_runtime(binary, data):
            item = None
            try:
                with original_runtime(binary, data) as state:
                    item = dict(pid=state[1]["pid"], profile=str(data), stoppedAndJoined=False)
                    receipt["snapshotProcesses"].append(item)
                    yield state
            finally:
                if item is not None:
                    item["stoppedAndJoined"] = True  # Original context kills and joins its own handle.

        actual.runtime = owned_runtime
        begin = time.monotonic()
        snapshot_data = profile / "actual-snapshots/data"
        snapshot_data.mkdir(parents=True)
        with (evidence / "actual-snapshots.log").open("w", encoding="utf-8") as log:
            with redirect_stdout(log), redirect_stderr(log):
                actual.snapshots(paths["runtime"], snapshot_data, paths["cli"])
        receipt["steps"].append(dict(name="actual-cli-runtime-snapshots", harness=str(harness),
                                     entrypoint="snapshots(runtime, data, cli), same as --snapshots",
                                     seconds=time.monotonic() - begin, exit=0))
        assert all(digest(Path(value["path"])) == value["sha256"] for value in binaries.values())
        receipt["checks"] = ["before-commit interruption with writer exclusion", "SQLite recovery equals original typed manifest",
            "retained originals equal source", "complete conversion within unchanged #365 caps", "cold reopen stable",
            "offline create/edit/delete with four unsealed operations", "original queue IDs/bytes/ancestry unchanged",
            "store handoff receipt retained", "both archives restored to separate destinations",
            "all original table schemas/columns/typed values equal", "exact snapshot/detached bytes and manifest digest",
            "unsupported-field HOLD preserves both generations", "incomplete reconciliation HOLD preserves later writes",
            "actual CLI/Runtime --snapshots checks", "owned Runtime processes stopped and joined", "binary hashes stable"]
        receipt["result"] = "PASS: Windows dev-binary chain; release gate HOLD"
    finally:
        receipt["elapsedSeconds"] = time.monotonic() - started
        save(evidence / "receipt.json", receipt)
    print(json.dumps(dict(result=receipt["result"], receipt=str(evidence / "receipt.json")), indent=2))


if __name__ == "__main__":
    main()
