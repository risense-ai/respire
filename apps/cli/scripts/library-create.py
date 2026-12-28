"""Exercise the actual CLI against one disposable, loopback-only Runtime fixture."""
import json
import os
import subprocess
import sys
import tempfile
import threading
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
        self.reply(200, self.server.health)

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers.get("Authorization"), payload))
        if self.server.mode == "conflict":
            return self.reply(409, {"code": "creation_conflict"})
        self.server.health.update(status="ready", store_ready=True,
                                  readiness=dict(local="ready", migration="none", sync="unbound"))
        if self.server.mode == "lost":
            return
        self.reply(201, {"local": "ready" if self.server.mode == "created" else "unknown"})


def exercise(binary, root, server):
    runtime = root / "runtime"
    runtime.mkdir()
    endpoint = runtime / "endpoint.json"
    destination = dict(instance_id="fixture", generation=7, data_dir=str(root))
    owner = dict(destination, account_id="synthetic", pid=42, server="respire", bin="fixture",
                 v=1, installation_root=str(root), url=f"http://127.0.0.1:{server.server_port}")
    endpoint.write_text(json.dumps(owner))
    fresh = dict(destination, pid=42, account_id="synthetic", status="degraded", store_ready=False,
                 capabilities=["readiness.v1", "library.create.v1"],
                 readiness=dict(local="uninitialized", migration="unknown", sync="unavailable"))
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RSRS_", "RESPIRE_", "ONEMEMORY_"))}
    env.update(HOME=str(root), USERPROFILE=str(root), RSRS_DATA_DIR=str(root),
               RSRS_RPC_PORT=str(server.server_port), RSRS_NO_AUTOSTART="1", RSRS_NO_AUTOSYNC="1")
    server.calls = []
    server.health = fresh

    def run(success=False, profile=root):
        flags = [] if success else ["--client-only"]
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
    for mode in ["created", "lost", "malformed", "conflict"]:
        server.mode = mode
        server.calls.clear()
        server.health = fresh.copy()
        result = run(success=mode == "created")
        assert server.calls == [discovery, ("/v1/library/create", discovery[1], destination), discovery], server.calls
        assert result["local"] == ("uninitialized" if mode == "conflict" else "ready"), result
        if mode != "created":
            assert result["reason"] == ("creation_conflict" if mode == "conflict" else "creation_outcome_unknown")
    assert set(root.iterdir()) == {runtime} and set(runtime.iterdir()) == {endpoint}
    print("Verified explicit CLI creation, refusals, conflict, malformed and lost replies without replay")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, HTTPServer(("127.0.0.1", 0), Fixture) as server:
        assert server.server_port != 15169
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            exercise(Path(sys.argv[1]).resolve(strict=True), Path(directory), server)
        finally:
            server.shutdown()
            worker.join()
