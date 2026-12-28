"""Compare two CLI binaries against a synthetic, scoped loopback transport."""
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import threading


NOTE = "synthetic offline note"
STEPS = [("remember", NOTE), ("show", "synthetic-id"), ("recall", "offline"),
         ("sync", None), ("show", "synthetic-id")]
SCOPE = dict(account_id="synthetic", generation=7, instance_id="offline")
TOKEN = secrets.token_hex(32)


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/api/health":
            return self.reply(self.server.owner)
        assert self.path == "/v1/health"
        self.server.discovery.append(self.headers.get("Authorization") == f"Bearer {TOKEN}")
        self.reply(self.server.health)

    def do_POST(self):
        self.server.posts += 1
        assert self.headers.get("Authorization") == f"Bearer {TOKEN}"
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        mcp = self.path == "/mcp"
        command, value = STEPS[len(self.server.calls) % len(STEPS)]
        failed = command == "sync"
        if mcp:
            assert json.loads(self.headers["X-Respire-Expected-Scope"]) == SCOPE
            assert body["params"]["name"] == f"memory_{command}"
            self.server.calls.append(body["params"])
            return self.reply(dict(jsonrpc="2.0", id=body["id"], result=dict(isError=failed,
                content=[dict(type="text", text="unbound" if failed else NOTE)])))
        assert self.path == "/api/rpc" and body["method"] == "cli.exec"
        assert body["scope"] == SCOPE and body["operation_id"] == body["idempotency_key"]
        args = body["args"]
        if "--progress-id" in args:
            pos = args.index("--progress-id")
            del args[pos:pos + 2]
        assert args == ["--json", command] + ([value] if value else [])
        self.server.calls.append(args)
        envelope = dict(command=command, status="fail" if failed else "ok",
                        summary=dict(reason="unbound") if failed else dict(content=NOTE),
                        items=[], actions=[], errors=["unbound"] if failed else [], related=[], details=None)
        self.reply(dict(v=1, id=body["id"], ok=not failed, exit=2 if failed else 0, bin="fixture",
                        operation_id=body["operation_id"], idempotency_key=body["idempotency_key"],
                        scope=SCOPE, envelope=envelope))


def exercise(binary, root, server, candidate):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RSRS_", "RESPIRE_", "ONEMEMORY_"))}
    env.update(HOME=str(root), USERPROFILE=str(root), RSRS_DATA_DIR=str(root), RSRS_RPC_PORT=str(server.server_port),
               RSRS_NO_AUTOSTART="1", RSRS_CLIENT_ONLY="1", RSRS_NO_AUTOSYNC="1")
    server.calls, server.discovery, server.posts = [], [], 0

    def run(*args, data=""):
        return subprocess.run([binary, "--client-only", *args], cwd=root, env=env, input=data,
                              capture_output=True, encoding="utf-8", timeout=15)

    outputs, frames = [], []
    for index, (command, value) in enumerate(STEPS):
        result = run("--json", command, *([value] if value else []))
        assert result.returncode == (2 if command == "sync" else 0), result
        outputs.append((result.returncode, json.loads(result.stdout)))
        key = {"remember": "content", "show": "id", "recall": "query"}.get(command)
        params = dict(name=f"memory_{command}", arguments={key: value} if key else {})
        frames.append(json.dumps(dict(jsonrpc="2.0", id=index + 1, method="tools/call", params=params)))
    mcp = run("mcp", data="\n".join(frames) + "\n")
    assert mcp.returncode == 0, mcp
    replies = [json.loads(line) for line in mcp.stdout.splitlines()]
    assert [r["result"]["isError"] for r in replies] == [False, False, False, True, False], replies
    assert len(server.calls) == 10 and not (root / "session.json").exists()
    if candidate:
        assert server.discovery == [True] * 7, server.discovery
    print(binary.name, [code for code, _ in outputs], "MCP", mcp.returncode, "calls", len(server.calls),
          "health discoveries", len(server.discovery))
    if candidate:
        good = server.health
        for change in [dict(generation=8), dict(readiness=None), dict(account_id="other")]:
            server.health = {**good, **change}
            refused = run("--json", "remember", NOTE)
            assert refused.returncode != 0, refused
            denied = run("mcp", data=frames[0] + "\n")
            assert json.loads(denied.stdout)["error"]["code"] == -32603, denied
            assert server.posts == 10
        server.health = good
        print("rejected stale generation, missing readiness and foreign account before POST")
        token_file = root / "runtime" / "token"
        token_file.unlink()
        server.health = {key: good[key] for key in (
            "status", "capabilities", "pid", "instance_id", "generation", "store_ready")}
        assert run("--json", "remember", NOTE).returncode != 0
        denied = run("mcp", data=frames[0] + "\n")
        assert json.loads(denied.stdout)["error"]["code"] == -32603, denied
        assert not token_file.exists() and server.posts == 10
        print("client-only missing bearer: zero token writes and zero business requests")
    return outputs, replies, server.calls


def compare(baseline, candidate):
    with tempfile.TemporaryDirectory() as directory, HTTPServer(("127.0.0.1", 0), Fixture) as server:
        assert server.server_port != 15169
        root = Path(directory)
        runtime = root / "runtime"
        runtime.mkdir()
        (runtime / "token").write_text(TOKEN)
        server.owner = dict(SCOPE, server="respire", bin="fixture", pid=42, v=1, data_dir=directory,
                            installation_root=directory, store_ready=True, credential_state="required",
                            url=f"http://127.0.0.1:{server.server_port}")
        (runtime / "endpoint.json").write_text(json.dumps(server.owner))
        server.health = dict(SCOPE, status="ready", capabilities=["readiness.v1"], pid=42,
                             data_dir=directory, store_ready=True,
                             readiness=dict(local="ready", migration="none", sync="unbound"))
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            expected = exercise(baseline, root, server, False)
            observed = exercise(candidate, root, server, True)
            assert observed == expected, (observed, expected)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    compare(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]))
