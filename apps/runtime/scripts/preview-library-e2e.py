"""Preview #400/#404/#405. Run with Python 3.9+ and a private debug Runtime copy.

    python -I preview-library-e2e.py /path/to/rsrs-runtime
    python -I preview-library-e2e.py /path/to/rsrs-runtime --cli /path/to/rsrs --snapshots

Both restarts intentionally kill the owned server to exercise cold WAL recovery.
A light-status failure is reported immediately and fails the run after CRUD.
"""

import argparse
from contextlib import closing, contextmanager
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

HOST = "127.0.0.1"
READY = dict(local="ready", migration="none", sync="unbound")


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def environment(root, port, token):
    allowed = {"SYSTEMROOT", "WINDIR", "PATH", "PATHEXT", "COMSPEC", "SYSTEMDRIVE",
               "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "LANG", "LC_ALL"}
    env = {k: v for k, v in os.environ.items() if k.upper() in allowed}
    env.update(dict.fromkeys(("USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA",
                              "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                              "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "TEMP", "TMP", "TMPDIR"), str(root)))
    env.update(RSRS_DATA_DIR=str(root / "data"), RSRS_RPC_TOKEN=token,
               RSRS_NO_AUTOSYNC="1", RSRS_CORE_TEST_MODE="1", RSRS_RPC_PORT=str(port))
    return env


@contextmanager
def runtime(binary, data):
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        port = sock.getsockname()[1]
    require(port != 15169, "refusing default port")
    token = secrets.token_hex(32)
    args = [binary, "serve", "--foreground", "--host", HOST, "--port", str(port), "--data-dir", data]
    with tempfile.TemporaryFile(dir=data.parent) as log:
        child = subprocess.Popen(args, env=environment(data.parent, port, token), cwd=data.parent,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log)

        def api(method, path, expected=200, body=None, auth=True):
            headers = {"Content-Type": "application/json"}
            if auth:
                headers["Authorization"] = "Bearer " + token
            with closing(http.client.HTTPConnection(HOST, port, timeout=6)) as conn:
                conn.request(method, "/v1/" + path, None if body is None else json.dumps(body), headers)
                response = conn.getresponse()
                raw = response.read()
            print(method, path, response.status, flush=True)
            if response.status != expected:
                detail = ascii(raw.decode(errors="replace").replace(token, "[redacted]")[:400])
                raise AssertionError(f"{method} {path} expected {expected}, got {response.status} {detail}")
            if expected == 204:
                require(not raw, "unexpected DELETE response body")
                return None
            return json.loads(raw)

        try:
            deadline = time.monotonic() + 16
            endpoint = data / "runtime" / "endpoint.json"
            while time.monotonic() < deadline:
                require(child.poll() is None, f"Runtime exited during startup ({child.returncode})")
                try:
                    if json.loads(endpoint.read_bytes())["pid"] == child.pid:
                        health = api("GET", "health")
                        if "readiness" in health:
                            break
                except (ConnectionError, FileNotFoundError, json.JSONDecodeError):
                    pass
                time.sleep(0.05)
            else:
                raise TimeoutError("Runtime startup or readiness publication")
            require(health["pid"] == child.pid, "wrong Runtime PID")
            require(data.samefile(health["data_dir"]), "wrong profile")
            require("library.create.v1" in health["capabilities"], "missing library.create.v1")
            print(health["status"], health["readiness"], "library.create.v1", flush=True)
            yield api, health, environment(data.parent, port, token)
            require(child.poll() is None, "Runtime stopped during probe")
            require(not (data / "session.json").exists(), "unexpected session after CRUD")
        except Exception:
            log.seek(max(0, log.seek(0, os.SEEK_END) - 2048))
            tail = log.read().decode(errors="replace").replace(token, "[redacted]")[-400:]
            if tail:
                print(ascii(tail), file=sys.stderr)
            raise
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=10)


def databases(data):
    return [p for p in data.glob("*.db") if p.name != "lock.db"]


def prepare(api, health, data, first, count, failures):
    request = {k: health[k] for k in ("instance_id", "generation", "data_dir")}
    if first:
        require(health["readiness"]["local"] == "uninitialized", "fresh profile already initialized")
        api("POST", "library/create", 401, request, auth=False)
        require(not databases(data), "anonymous create initialized a store")
        api("POST", "library/create", 409, dict(request, generation=request["generation"] + 1))
        require(not databases(data), "rejected create initialized a store")
        created = api("POST", "library/create", 201, request)
        require(created.get("local") == "ready", "unexpected library response")
    else:
        require(health["readiness"] == READY and health["store_ready"], "cold restart lost readiness")
    api("POST", "library/create", 409, request)
    ready = api("GET", "health")
    require(ready["pid"] == health["pid"] and data.samefile(ready["data_dir"]), "owner changed")
    require(ready["readiness"] == READY and ready["store_ready"], f"readiness {ready['readiness']}")
    require(not (data / "session.json").exists(), "unexpected session")
    db, = databases(data)
    require(db.resolve(strict=True).parent == data, "unexpected database location")
    try:
        light = api("GET", "status/light")
        require(isinstance(light.get("space_id"), str), "missing light-status space")
        for key in ("memory_count", "local_total", "diary_count", "indexed_count"):
            require(type(light.get(key)) is int and light[key] >= 0, f"invalid light-status {key}")
        # A soft-deleted memory counts toward local_total only.
        expected = (count, 0 if first else 1)
        observed = (light["memory_count"], light["local_total"])
        require(observed == expected, f"light-status active/total expected {expected}, got {observed}")
        print("light active/total", observed, flush=True)
    except AssertionError as error:
        failures.append(str(error))
        print(error, flush=True)
    return db


def check_item(item, expected):
    for field, value in expected.items():
        require(item[field] == value, f"REST mismatch in {field}")
    for field in ("id", "created_at", "updated_at"):
        require(isinstance(item[field], str) and item[field], f"invalid {field}")
    return dict(expected, id=item["id"], created_at=item["created_at"], updated_at=item["updated_at"])


def check_sql(db, item=None):
    columns = "id title content kind tags project importance parent_id created_at updated_at".split()
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        require(con.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "integrity failure")
        require(con.execute("PRAGMA user_version").fetchone() == (2,), "unexpected schema")
        cursor = con.execute("SELECT * FROM memory_entries")
        require([col[0] for col in cursor.description] == columns, "memory_entries columns changed")
        rows = cursor.fetchall()
        expected = []
        if item is not None:
            expected.append((item["id"], item["title"], item["content"], item["category"],
                             ",".join(item["tags"]), item["project"], item["importance"], "",
                             item["created_at"], item["updated_at"]))
        require(rows == expected, f"unexpected active SQLite rows ({len(rows)})")
        require(con.execute("SELECT count(*) FROM sync_outbox").fetchone() == (0,), "unbound queue")
        print("SQLite active", len(rows), "outbox 0", flush=True)


def exercise(binary, data):
    failures = []
    with runtime(binary, data) as (api, health, _):
        db = prepare(api, health, data, first=True, count=0, failures=failures)
        check_sql(db)
        payload = dict(title="Preview fixture", content="First structured row \u2603", project="preview",
                       category="context", tags=["fixture", "local"], importance="trivial")
        created = check_item(api("POST", "memories", 201, payload), payload)
        path = "memories/" + created["id"]
        check_sql(db, created)
        check_item(api("GET", path), created)
        changes = dict(title="Edited", content="Updated \u2603\n" + "body " * 256 + "end")
        expected = dict(payload, **changes, id=created["id"], created_at=created["created_at"])
        updated = check_item(api("PATCH", path, body=changes), expected)
        check_sql(db, updated)

    with runtime(binary, data) as (api, health, _):
        db = prepare(api, health, data, first=False, count=1, failures=failures)
        check_sql(db, updated)
        check_item(api("GET", path), updated)
        api("DELETE", path, 204)
        api("GET", path, 404)
        check_sql(db)

    with runtime(binary, data) as (api, health, _):
        db = prepare(api, health, data, first=False, count=0, failures=failures)
        api("GET", path, 404)
        check_sql(db)
    if failures:
        raise SystemExit(f"{len(failures)} light-status failures across three boots")
    print("Verified library creation, status, CRUD and two cold restarts")


@contextmanager
def client_session(binary, data, cli):
    with runtime(binary, data) as (api, health, env):
        env.update(RSRS_NO_AUTOSTART="1", RSRS_NO_UPDATE_CHECK="1")

        def invoke(*args, request=None, failure=False):
            owned = api("GET", "health")
            endpoint = json.loads((data / "runtime" / "endpoint.json").read_bytes())
            require(endpoint["pid"] == owned["pid"] == health["pid"], "CLI owner changed")
            require(data.samefile(owned["data_dir"]), "CLI profile changed")
            message = (json.dumps(request) + "\n").encode() if request else b""
            proc = subprocess.run([cli, "--client-only", *args], cwd=data.parent, env=env,
                                  input=message, capture_output=True, timeout=30)
            require(env["RSRS_RPC_TOKEN"].encode() not in proc.stdout + proc.stderr, "credential echo")
            label = "snapshot " + args[2] if args[:2] == ("--json", "snapshot") else args[0]
            require(proc.returncode == (1 if failure else 0),
                    f"{label} exit {proc.returncode}: stdout={proc.stdout!r} stderr={proc.stderr!r}")
            reply = json.loads(proc.stdout)
            if request:
                require(reply["id"] == 1 and not reply["result"].get("isError"), "MCP error")
                reply = json.loads(reply["result"]["content"][0]["text"])
            require(reply["status"] == ("fail" if failure else "ok"), "unexpected client status")
            command = label if label.startswith("snapshot ") else reply["command"]
            print("MCP" if request else "CLI", command, "expected refusal" if failure else reply["status"])
            return reply

        yield api, health, invoke, env["RSRS_RPC_TOKEN"]


def clients(binary, data, cli):
    with client_session(binary, data, cli) as (api, health, invoke, _):
        def tool(name, **arguments):
            return invoke("mcp", request=dict(jsonrpc="2.0", id=1, method="tools/call",
                          params=dict(name="memory_" + name, arguments=arguments)))

        invoke("--json", "library-create", "--profile", data)
        first = invoke("--json", "remember", "azalea garden", "--title", "Azalea", "--force",
                       "--importance", "important")["summary"]["id"]
        check = tool("show", id=first)
        require("azalea garden" in json.dumps(check["details"]), "CLI body missing from MCP")
        hits = invoke("--json", "recall", "azalea")["details"]
        require(any(row["entry"]["id"] == first for row in hits), "CLI recall missed its record")
        second = tool("remember", title="Cedar", content="cedar meadow", importance="important",
                      force=True)["summary"]["id"]
        hits = tool("recall", query="cedar")["details"]
        require(any(row["id"] == second for row in hits), "MCP recall missed its record")
        invoke("--json", "sync", failure=True)
        for ident, content in [(first, "azalea garden"), (second, "cedar meadow")]:
            for result in (tool("show", id=ident), invoke("--json", "show", ident)):
                require(content in json.dumps(result["details"]), "body unavailable after failed sync")
        require(api("GET", "health")["pid"] == health["pid"], "Runtime restarted during local use")


def snapshots(binary, data, cli):
    offline = data.parent / "offline copy"
    exported = data.parent / "entries.json"
    with client_session(binary, data, cli) as (api, health, invoke, token):
        invoke("--json", "library-create", "--profile", data)
        live, = databases(data)
        payload = dict(title="Offline", content="WAL row \u2603\n" + "body " * 512 + "tail",
                       category="context", project="preview", tags=["local", "fixture"], importance="important")
        with closing(sqlite3.connect(live.as_uri() + "?mode=ro", uri=True)) as pinned:
            pinned.execute("BEGIN")
            require(not pinned.execute("SELECT * FROM memory_entries").fetchall(), "expected empty source")
            item = check_item(api("POST", "memories", 201, payload), payload)
            grant = invoke("--json", "grant", "create", "--root", item["id"], "--label", "private")
            require(live.with_name(live.name + "-wal").stat().st_size > 32, "missing committed WAL")
            created = invoke("--json", "snapshot", "create", "--note", "WAL fixture")["details"]
            require(not pinned.execute("SELECT * FROM memory_entries").fetchall(), "reader changed")
        ident = created["id"]
        listed = invoke("--json", "snapshot", "list")["details"]
        require(listed["snapshots"] == [created] and not listed["problems"], "inventory mismatch")
        image = data / "snapshots" / (ident + ".db")
        original = image.read_bytes()
        require(hashlib.sha256(original).hexdigest() == created["database_sha256"], "digest mismatch")
        require(token.encode() not in original and grant["details"]["token"].encode() not in original,
                "credential in snapshot")
        check_sql(image, item)
        invoke("--json", "export", exported)
        changed = api("PATCH", "memories/" + item["id"], body={"content": "later edit"})
        restore = ("--json", "snapshot", "restore-detached", ident, "--destination")
        reply = invoke(*restore, offline)
        require(reply["summary"]["action"] == "restored_detached" and reply["details"]["id"] == ident,
                "unexpected restore receipt")
        restored = offline / "detached.db"
        require(restored.samefile(reply["details"]["path"]), "wrong detached path")
        invoke(*restore, offline, failure=True)
        invoke(*restore, data, failure=True)
        invoke(*restore, "relative-copy", failure=True)
        require(not (data.parent / "relative-copy").exists(), "relative destination created")
        missing = data.parent / "missing-copy"
        invoke("--json", "snapshot", "restore-detached", "missing", "--destination", missing,
               failure=True)
        require(not missing.exists(), "missing snapshot created a destination")
        require(list(offline.iterdir()) == [restored], "unexpected offline state")
        require(image.read_bytes() == restored.read_bytes() == original, "recovery image changed")
        require(changed["content"] == "later edit", "live edit missing")
        check_sql(live, changed)
        with closing(sqlite3.connect(live.as_uri() + "?mode=ro", uri=True)) as db:
            grants = db.execute("SELECT id, token_hash FROM access_grants").fetchall()
            require(len(grants) == 1 and grants[0][0] == grant["details"]["grant"]["id"], "lost live grant")
            require(grants[0][1].encode() not in original, "grant hash in snapshot")
        ready = api("GET", "health")
        require(ready["pid"] == health["pid"] and ready["readiness"] == READY, "source binding changed")
        image.write_bytes(original[:-1])
        try:
            corrupt = data.parent / "corrupt-copy"
            invoke(*restore, corrupt, failure=True)
            require(not corrupt.exists(), "invalid recovery directory survived")
            require(restored.read_bytes() == original, "failed recovery changed prior evidence")
            check_sql(live, changed)
        finally:
            image.write_bytes(original)

    check_sql(restored, item)
    with closing(sqlite3.connect(restored.as_uri() + "?mode=ro", uri=True)) as db:
        require(not db.execute("SELECT 1 FROM access_grants").fetchone(), "grant restored")
    target = data.parent / "import" / "data"
    target.mkdir(parents=True, mode=0o700)
    with client_session(binary, target, cli) as (api, _, invoke, _):
        invoke("--json", "library-create", "--profile", target)
        require(invoke("--json", "import", exported)["summary"]["imported"] == 1, "import count")
        imported, = databases(target)
        with closing(sqlite3.connect(imported.as_uri() + "?mode=ro", uri=True)) as db:
            new_id, = db.execute("SELECT id FROM memory_entries").fetchone()
        require(new_id != item["id"], "import reused source identity")
        check_sql(imported, dict(item, id=new_id))
        require(api("GET", "health")["readiness"] == READY, "import bound the new profile")
    print("Verified detached snapshot and offline import with SQLite", sqlite3.sqlite_version)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--snapshots", action="store_true", help="exercise Preview snapshot CLI and offline import")
    args = parser.parse_args()
    if args.snapshots and not args.cli:
        parser.error("--snapshots requires --cli")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="rsrs-preview-") as directory:
        root = Path(directory).resolve()
        if sys.platform == "win32":
            subprocess.run(["icacls", str(root), "/inheritance:r", "/grant:r",
                            os.environ["USERNAME"] + ":(OI)(CI)F"], check=True, stdout=subprocess.DEVNULL)
        data = root / "data"
        data.mkdir(mode=0o700)
        if args.cli:
            run = snapshots if args.snapshots else clients
            run(binary, data, args.cli.resolve(strict=True))
        else:
            exercise(binary, data)


if __name__ == "__main__":
    main()
