"""Run: py -3 -I library-create.py /path/to/rsrs /path/to/rsrs-runtime.

Mock HTTP outcomes retain a real, owned Runtime process for native identity checks.
"""
from contextlib import contextmanager
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import socket
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, value):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.server.calls.append((self.path, self.headers.get("Authorization")))
        if self.headers.get("Authorization") != self.server.bearer:
            return self.reply(401, {"code": "unauthorized"})
        self.reply(200, self.server.health)

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers.get("Authorization"), payload))
        refusals = dict(conflict=409, unauthorized=401, forbidden=403, refused=400)
        if self.server.mode in refusals:
            return self.reply(refusals[self.server.mode], {"code": self.server.mode})
        if self.server.mode == "lost-uncommitted":
            return
        self.server.health.update(status="ready", store_ready=True,
                                  generation=8, account_id=hashlib.sha256(b"local").hexdigest(),
                                  readiness=dict(local="ready", migration="none", sync="unbound"))
        self.server.health.update(self.server.substitute)
        if self.server.mode == "rotated-token":
            self.server.bearer = "Bearer rotated-fixture-bearer"
        if self.server.mode == "exited-process":
            self.server.native.kill()
            self.server.native.wait(timeout=10)
        if self.server.mode == "denied-ready":
            return self.reply(403, {"code": "forbidden"})
        if self.server.mode == "lost":
            return
        self.reply(201, {"local": "unknown" if self.server.mode == "malformed" else "ready"})


def exercise(binary, root, server):
    runtime = root / "runtime"
    runtime.mkdir()
    endpoint = runtime / "endpoint.json"
    destination = dict(instance_id="fixture", generation=7, data_dir=str(root))
    owner = dict(destination, account_id="synthetic", pid=server.native.pid, server="respire", bin="fixture",
                 v=1, installation_root=str(root), url=f"http://127.0.0.1:{server.server_port}")
    endpoint.write_text(json.dumps(owner))
    fresh = dict(destination, pid=server.native.pid, account_id="synthetic", status="degraded", store_ready=False,
                 capabilities=["readiness.v1", "library.create.v1"],
                 readiness=dict(local="uninitialized", migration="unknown", sync="unavailable"))
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RSRS_", "RESPIRE_", "ONEMEMORY_"))}
    env.update(HOME=str(root), USERPROFILE=str(root), RSRS_DATA_DIR=str(root),
               RSRS_RPC_PORT=str(server.server_port), RSRS_NO_AUTOSTART="1", RSRS_NO_AUTOSYNC="1")
    server.calls = []
    server.health = fresh
    server.bearer = "Bearer fixture-bearer"
    server.substitute = {}

    def run(success=False, profile=root, client_only=True):
        flags = ["--client-only"] if client_only else []
        out = subprocess.run([binary, *flags, "--json", "library-create", "--profile", profile],
                             env=env, cwd=root, capture_output=True, encoding="utf-8", timeout=12)
        assert "fixture-bearer" not in out.stdout + out.stderr
        result = json.loads(out.stdout)
        assert (out.returncode == 0) == success, out
        assert result["status"] == ("ok" if success else "fail"), result
        return result["summary"]

    run()
    assert not (runtime / "token").exists()
    env["RSRS_RPC_TOKEN"] = "fixture-bearer"
    run(profile=runtime)
    endpoint.write_text(json.dumps(dict(owner, url="http://192.0.2.1:1")))
    run()
    endpoint.write_text(json.dumps(owner))
    assert not server.calls
    discovery = ("/v1/health", "Bearer fixture-bearer")
    for change in [dict(capabilities=[cap]) for cap in fresh["capabilities"]] + [
            dict(generation=8), dict(account_id="other"), dict(instance_id="other"), dict(pid=43),
            dict(data_dir=str(runtime)), dict(readiness=None), dict(store_ready=True), dict(status="starting"),
            dict(readiness=dict(local="locked", migration="required", sync="unavailable")),
            dict(store_ready=True, readiness=dict(local="ready", migration="none", sync="unbound"))]:
        server.health = dict(fresh, **change)
        server.calls.clear()
        run()
        assert server.calls == [discovery], (change, server.calls)
    for mode in ["created", "lost", "malformed", "conflict", "unauthorized", "forbidden", "refused",
                 "lost-uncommitted", "denied-ready", "rotated-token"]:
        server.mode = mode
        server.calls.clear()
        server.health = fresh.copy()
        server.bearer = discovery[1]
        result = run(success=mode == "created")
        assert server.calls == [discovery, ("/v1/library/create", discovery[1], destination), discovery], server.calls
        assert result["local"] == (
            None if mode == "rotated-token" else "uninitialized" if mode in
            ["conflict", "unauthorized", "forbidden", "refused", "lost-uncommitted"] else "ready"), result
        if mode != "created":
            assert result["replayed"] is False, result
            expected = {"conflict":"creation_conflict", "unauthorized":"unauthorized",
                        "forbidden":"unauthorized", "denied-ready":"unauthorized", "refused":"creation_refused"}
            assert result["reason"] == expected.get(mode, "creation_outcome_unknown"), result
    server.mode = "created"
    for change in [dict(generation=7), dict(generation=9), dict(account_id="substituted-owner"),
                   dict(instance_id="substituted-instance"), dict(pid=server.native.pid + 1),
                   dict(data_dir=str(runtime)), dict(status="starting"), dict(readiness=None),
                   dict(readiness=dict(local="ready", migration="unknown", sync="unbound"))]:
        server.health = fresh.copy()
        server.bearer = discovery[1]
        server.calls.clear()
        server.substitute = change
        result = run()
        assert result["reason"] == "creation_outcome_unknown", (change, result)
        assert server.calls == [discovery, ("/v1/library/create", discovery[1], destination), discovery], server.calls
    server.substitute = {}
    server.calls.clear()
    server.health = fresh.copy()
    run(success=True, client_only=False)
    assert server.calls == [discovery, ("/v1/library/create", discovery[1], destination), discovery]
    server.mode = "exited-process"
    server.calls.clear()
    server.health = fresh.copy()
    result = run()
    assert result["reason"] == "creation_outcome_unknown", result
    assert result["local"] is None and result["replayed"] is False, result
    assert server.calls == [discovery, ("/v1/library/create", discovery[1], destination), discovery]
    assert set(root.iterdir()) == {runtime} and set(runtime.iterdir()) == {endpoint}
    print("Verified native process pin, expected creation transition, refusals, substitutions and single-observation lost replies")


@contextmanager
def native_runtime(binary, root):
    root.mkdir()
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    assert port != 15169
    env = {k:v for k,v in os.environ.items() if k.upper() in
           {"SYSTEMROOT", "WINDIR", "PATH", "PATHEXT", "COMSPEC", "SYSTEMDRIVE", "PROCESSOR_ARCHITECTURE"}}
    env.update(dict.fromkeys(("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME",
                             "XDG_DATA_HOME", "XDG_CACHE_HOME", "TEMP", "TMP"), str(root)))
    profile = root / "data"
    profile.mkdir()
    env.update(RSRS_DATA_DIR=str(profile), RSRS_RPC_PORT=str(port), RSRS_NO_AUTOSYNC="1",
               RSRS_CORE_TEST_MODE="1", RSRS_RPC_TOKEN="native-fixture-bearer")
    with tempfile.TemporaryFile(dir=root) as log:
        child = subprocess.Popen([binary, "serve", "--foreground", "--host", "127.0.0.1",
                                  "--port", str(port), "--data-dir", profile], env=env, cwd=root,
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            deadline = time.monotonic() + 15
            while True:
                assert child.poll() is None, "owned native Runtime exited before publication"
                try:
                    if json.loads((profile / "runtime" / "endpoint.json").read_bytes())["pid"] == child.pid:
                        break
                except (FileNotFoundError, json.JSONDecodeError):
                    pass
                assert time.monotonic() < deadline, "owned native Runtime publication timed out"
                time.sleep(0.02)
            yield child
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, HTTPServer(("127.0.0.1", 0), Fixture) as server:
        assert server.server_port != 15169
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            root = Path(directory).resolve()
            if sys.platform == "win32":
                subprocess.run(["icacls", str(root), "/inheritance:r", "/grant:r",
                                os.environ["USERNAME"] + ":(OI)(CI)F"], check=True, stdout=subprocess.DEVNULL)
            client = root / "client"
            client.mkdir()
            with native_runtime(Path(sys.argv[2]).resolve(strict=True), root / "native") as native:
                server.native = native
                exercise(Path(sys.argv[1]).resolve(strict=True), client, server)
        finally:
            server.shutdown()
            worker.join()
