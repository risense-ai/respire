"""#411 native multi-store publication stops and keyless selected-store handoff."""
import argparse
from contextlib import closing
import http.client
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent

spec = importlib.util.spec_from_file_location("recovery", HERE / "preview-recovery-rehearsal.py")
recovery = importlib.util.module_from_spec(spec)
spec.loader.exec_module(recovery)
library = recovery.load("preview_library_handoff", HERE / "preview-library-e2e.py")
TEST = "migration::preview::tests::handoff_rehearsal::synthetic_child"


def environment(case, target, action, boundary):
    env = library.environment(case, 0, secrets.token_hex(32))
    env.update(RSRS_DATA_DIR=str(case), CARGO_TARGET_DIR=str(target),
               PREVIEW_411_HANDOFF_ACTION=action, PREVIEW_411_HANDOFF_BOUNDARY=str(boundary))
    return env


def wait_marker(child, path, expected):
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        assert child.poll() is None, f"child exited before {expected} ({child.returncode})"
        if path.exists() and path.read_text() == expected:
            return
        time.sleep(0.01)
    raise TimeoutError(expected)


def native(binary, case, target, action, boundary, result):
    command = [str(binary), "--ignored", "--exact", TEST, "--nocapture", "--test-threads=1"]
    started = time.monotonic()
    with (case / (action + ".log")).open("wb") as log:
        child = subprocess.Popen(command, cwd=case, env=environment(case, target, action, boundary),
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        try:
            code = child.wait(timeout=60)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=10)
    result["processes"].append(dict(action=action, pid=child.pid, exit=child.returncode,
                                    seconds=time.monotonic() - started, joined=True))
    assert code == 0, f"{action} failed; see {case / (action + '.log')}"
    assert "1 passed" in (case / (action + ".log")).read_text(errors="replace"), "native test did not execute"


def stop_publication(binary, case, target, boundary, result):
    command = [str(binary), "--ignored", "--exact", TEST, "--nocapture", "--test-threads=1"]
    with (case / "prepare.log").open("wb") as log:
        child = subprocess.Popen(command, cwd=case, env=environment(case, target, "prepare", boundary),
                                 stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT)
        try:
            marker = case / "handoff-boundary"
            wait_marker(child, marker, "seeded")
            metadata = json.loads((case / "handoff.json").read_bytes())
            metadata["claimsSha256"] = {
                row["space"]: recovery.digest(recovery.local_path(row["path"]).with_name("owner.receipt"))
                for row in metadata["stores"] if row["space"] != "parent"}
            original = {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                        for row in metadata["stores"]}
            recovery.save(case / "legacy-manifests.json", original)
            child.stdin.write(b"continue\n")
            child.stdin.flush()
            wait_marker(child, marker, "publishing-" + str(boundary))
            child.kill()
            child.wait(timeout=10)
            assert child.returncode != 0
            result["processes"].append(dict(action="terminate-publication", pid=child.pid,
                                             boundary=boundary, exit=child.returncode, joined=True))
            return metadata, original
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=10)
            child.stdin.close()


def memory_receipts(snapshot):
    columns = snapshot["tables"]["meta"]["columns"]
    key, value = columns.index("key"), columns.index("value")
    return {r[key]["value"]: r[value]["value"] for r in snapshot["tables"]["meta"]["rows"]
            if r[key]["value"].startswith("v1_memory_receipt_")}


def verify_generation(case, metadata, original):
    manifests = {}
    for row in metadata["stores"]:
        path = recovery.local_path(row["path"])
        current = recovery.manifest(path)
        assert current["version"] == 2
        old = original[row["space"]]
        # Compare all original sealed queue columns independently; device-only
        # work changes only its delivery state at migration.
        old_table = old["tables"]["sync_outbox"]
        new_table = current["tables"]["sync_outbox"]
        for column in old_table["columns"]:
            if column == "state":
                continue
            left = old_table["columns"].index(column)
            right = new_table["columns"].index(column)
            assert [r[left] for r in old_table["rows"]] == [r[right] for r in new_table["rows"]], (row["name"], column)
        state = new_table["columns"].index("state")
        expected = "pending" if row["space"] == "parent" else "device_pending"
        assert all(r[state]["value"] == expected for r in new_table["rows"])
        previous_receipts, converted_receipts = memory_receipts(old), memory_receipts(current)
        assert previous_receipts and previous_receipts.keys() == converted_receipts.keys()
        for key, raw in previous_receipts.items():
            converted = json.loads(converted_receipts[key])
            item = converted.pop("item")
            assert converted == json.loads(raw), "original receipt authority changed"
            assert item["content"] == "legacy data"
            # Projection appends one item before the old closing brace.
            assert converted_receipts[key].startswith(raw[:raw.rfind("}")]), "original receipt bytes changed"
        backups = list(path.parent.glob(path.name + ".bak-pre-v2-*"))
        assert len(backups) == 1
        assert recovery.manifest(backups[0]) == old, "verified legacy generation changed"
        manifests[row["space"]] = current
    recovery.save(case / "published-manifests.json", manifests)
    return manifests


def runtime_read(binary, case, metadata, result, refusal=None):
    root = recovery.local_path(metadata["root"])
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    assert port != 15169
    token = secrets.token_hex(32)
    env = library.environment(case, port, token)
    env["RSRS_DATA_DIR"] = str(root)
    command = [str(binary), "serve", "--foreground", "--host", "127.0.0.1",
               "--port", str(port), "--data-dir", str(root)]
    with (case / ("runtime-" + refusal + ".log" if refusal else "runtime.log")).open("wb") as log:
        child = subprocess.Popen(command, cwd=case, env=env, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=log)
        try:
            pending = refusal == "pending-migration"
            if refusal and not pending:
                code = child.wait(timeout=20)
                assert code != 0, refusal + " started a serving Runtime"
                assert not (root / "runtime/endpoint.json").exists(), refusal + " published an endpoint"
                result.setdefault("runtimeRefusals", []).append(dict(reason=refusal, pid=child.pid, exit=code))
                return
            def get(path):
                with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=3)) as connection:
                    connection.request("GET", "/v1/" + path, headers={"Authorization": "Bearer " + token})
                    response = connection.getresponse()
                    return response.status, json.loads(response.read())

            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                assert child.poll() is None, f"Runtime exited; see {case / 'runtime.log'}"
                try:
                    status, health = get("health")
                    expected = "locked" if pending else "ready"
                    if status == 200 and health.get("readiness", {}).get("local") == expected:
                        break
                except (ConnectionError, OSError):
                    pass
                time.sleep(0.05)
            else:
                raise TimeoutError("keyless selected Runtime readiness")
            assert health["pid"] == child.pid and root.samefile(health["data_dir"])
            if pending:
                assert "library.migrate.v1" in health["capabilities"]
                assert get("memories/beta")[0] == 503, "pending library admitted business reads"
                result["runtimeRecoveryAdmission"] = dict(pid=child.pid, local="locked",
                    migrationAvailable=True, businessRead=503)
                return
            status, record = get("memories/beta")
            assert status == 200 and record["content"] == "legacy data", "selected beta not readable"
            assert get("memories/alpha")[0] == 404, "inactive alpha leaked into selected store"
            assert get("memories/parent")[0] == 404, "parent fallback leaked into selected store"
            result["runtime"] = dict(pid=child.pid, port=port, profile=str(root),
                                     selected="beta", keylessRead=True, joined=False)
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=10)
            result["processes"].append(dict(action="actual-runtime-" + refusal if refusal else "actual-runtime", pid=child.pid,
                                             exit=child.returncode, joined=True))
            if "runtime" in result:
                result["runtime"]["joined"] = True
            # SIGKILL leaves publication behind. Retire only the endpoint of
            # this verified, joined serving probe before testing refusal.
            publication = result.get("runtimeRecoveryAdmission" if pending else "runtime", {})
            endpoint = root / "runtime/endpoint.json"
            if publication.get("pid") == child.pid and endpoint.exists():
                saved = json.loads(endpoint.read_bytes())
                assert saved["pid"] == child.pid and root.samefile(saved["data_dir"]), "unowned endpoint"
                endpoint.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("app-test", "runtime", "target", "evidence"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--runtime-source", required=True, help="main-worker source identity for the supplied binary")
    args = parser.parse_args()
    app, runtime, target = (path.resolve(strict=True) for path in (args.app_test, args.runtime, args.target))
    evidence = args.evidence.resolve()
    evidence.mkdir(parents=True, exist_ok=False)
    profile = Path(tempfile.mkdtemp(prefix="p411-handoff-", dir=target)).resolve()
    receipt = dict(result="INCOMPLETE", stopOwner="Kepler / preview-handoff-rehearsal.py", pid=os.getpid(),
                   profile=str(profile), cases=[], binaries={str(path): recovery.digest(path) for path in (app, runtime)},
                   sourceBase="c08ab015b548e234eaebdd28cf393376ed1d1f57",
                   runtimeSource=args.runtime_source,
                   packagedPlatforms="UNTESTED", interruption="native App test-only publication callbacks")
    receipt["harnessSources"] = {str(path.relative_to(recovery.ROOT)): recovery.digest(path) for path in (
        Path(__file__).resolve(), HERE / "preview-recovery-rehearsal.py", HERE / "preview-library-e2e.py",
        recovery.ROOT / "apps/runtime/crates/app/src/migration/preview_tests.rs",
        recovery.ROOT / "apps/runtime/crates/app/src/migration/preview_handoff_rehearsal.rs")}
    receipt["appSourceCommit"] = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=recovery.ROOT, text=True).strip()
    receipt["appSourceDirty"] = bool(subprocess.check_output(
        ["git", "status", "--porcelain"], cwd=recovery.ROOT, text=True).strip())
    started = time.monotonic()
    try:
        for boundary in range(5):
            case = profile / str(boundary)
            case.mkdir()
            result = dict(boundary=boundary, processes=[])
            receipt["cases"].append(result)
            metadata, original = stop_publication(app, case, target, boundary, result)
            root = recovery.local_path(metadata["root"])
            claims = metadata["claimsSha256"]
            assert claims == {row["space"]: recovery.digest(recovery.local_path(row["path"]).with_name("owner.receipt"))
                              for row in metadata["stores"] if row["space"] != "parent"}
            result["claimsSha256"] = claims
            frozen = {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                      for row in metadata["stores"]}
            native(app, case, target, "pending", boundary, result)
            runtime_read(runtime, case, metadata, result, refusal="pending-migration")
            assert frozen == {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                              for row in metadata["stores"]}, "pending admission changed a store"
            if boundary == 0:
                alpha = next(row for row in metadata["stores"] if row["name"] == "alpha")
                claim = recovery.local_path(alpha["path"]).with_name("owner.receipt")
                original_claim = claim.read_bytes()
                frozen = {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                          for row in metadata["stores"]}
                try:
                    claim.write_bytes(b"synthetic-tampered-claim")
                    native(app, case, target, "refuse", boundary, result)
                    assert "claim" in (case / "refusal.txt").read_text(), "unrelated refusal"
                    assert frozen == {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                                      for row in metadata["stores"]}, "refusal mutated a store"
                finally:
                    claim.write_bytes(original_claim)
                result["tamperedInactiveClaim"] = "refused without store mutation; original restored"
            native(app, case, target, "resume", boundary, result)
            published = verify_generation(case, metadata, original)
            native(app, case, target, "verify", boundary, result)
            assert json.loads((case / "resume.json").read_bytes()) == json.loads((case / "verify.json").read_bytes())
            assert published == {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                                 for row in metadata["stores"]}, "second restart drifted"
            if boundary == 4:
                beta = next(row for row in metadata["stores"] if row["name"] == "beta")
                claim = recovery.local_path(beta["path"]).with_name("owner.receipt")
                original_claim = claim.read_bytes()
                try:
                    claim.write_bytes(b"synthetic-invalid-active-claim")
                    runtime_read(runtime, case, metadata, result, refusal="active-claim")
                    assert published == {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                                         for row in metadata["stores"]}, "claim refusal mutated a store"
                finally:
                    claim.write_bytes(original_claim)
                result["tamperedActiveClaim"] = "Runtime refused before endpoint; exact claim restored"
            runtime_read(runtime, case, metadata, result)
            assert published == {row["space"]: recovery.manifest(recovery.local_path(row["path"]))
                                 for row in metadata["stores"]}, "Runtime cold read mutated stores"
            assert recovery.digest(root / "session.json") == metadata["sessionSha256"]
            assert claims == {row["space"]: recovery.digest(recovery.local_path(row["path"]).with_name("owner.receipt"))
                              for row in metadata["stores"] if row["space"] != "parent"}, "claim bytes changed"
            result["result"] = "PASS"
        assert all(recovery.digest(Path(path)) == value for path, value in receipt["binaries"].items())
        receipt["result"] = "PASS: five native publication stops, keyless normal-entrypoint handoff; packaged HOLD"
    finally:
        receipt["seconds"] = time.monotonic() - started
        recovery.save(evidence / "receipt.json", receipt)
    print(json.dumps(dict(result=receipt["result"], receipt=str(evidence / "receipt.json")), indent=2))


if __name__ == "__main__":
    main()
