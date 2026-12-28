"""Run with: python -I apps/runtime/scripts/model-switch-keyless-e2e.py /path/to/rsrs-runtime.

Exercise real Runtime model entries with local ONNX bytes and no credentials or test mode.
"""
from contextlib import closing
import hashlib
import http.client
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import uuid

sys.dont_write_bytecode = True
repo = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location("preview", repo / "apps/runtime/scripts/preview-library-e2e.py")
preview = importlib.util.module_from_spec(spec)
spec.loader.exec_module(preview)
isolated_environment = preview.environment
def environment(*args):
    result = isolated_environment(*args)
    result.pop("RSRS_CORE_TEST_MODE", None)
    return result
preview.environment = environment

weights = bytes.fromhex(
    "08093a8a010a1c0a0566697865641209656d62656464696e6722084964656e74697479120973796e7468657469632a1f0801"
    "0804100122100000803f000000000000000000000000420566697865645a210a09696e7075745f69647312140a120807120e"
    "0a0208010a081206746f6b656e73621b0a09656d62656464696e67120e0a0c080112080a0208010a0208044202100d")
tokenizer = b'{"version":"1.0","model":{"type":"WordLevel","vocab":{"[UNK]":0},"unk_token":"[UNK]"}}'

def resource(path, content):
    path.write_bytes(content)
    return dict(path=str(path), size=len(content), sha256=hashlib.sha256(content).hexdigest())

def wait(api, receipt, expected="completed"):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        state = api("GET", "operations/" + receipt["operation_id"])
        if state["state"] in ("completed", "failed", "cancelled"):
            assert state["state"] == expected, state
            return state
        time.sleep(0.1)
    raise TimeoutError("model operation did not finish")

def generation(api):
    return api("GET", "models/engine")["active_selection"]["generation"]

binary = str(Path(sys.argv[1]).resolve(strict=True))
print("Runtime SHA256", hashlib.sha256(Path(binary).read_bytes()).hexdigest(), flush=True)
with tempfile.TemporaryDirectory(prefix="respire-p405model-native-") as temporary:
    root = Path(temporary)
    if sys.platform == "win32":
        subprocess.run(["icacls", str(root), "/inheritance:r", "/grant:r",
                        os.environ["USERNAME"] + ":(OI)(CI)F"],
                       check=True, stdout=subprocess.DEVNULL)
    data = root / "data"
    data.mkdir()
    with preview.runtime(binary, data) as (api, health, env):
        api("POST", "library/create", 201, {k: health[k] for k in ("instance_id", "generation", "data_dir")})
        def rpc(method, payload=None):
            health = api("GET", "health")
            identity = uuid.uuid4().hex
            body = dict(v=1, id=identity, operation_id=identity, idempotency_key=identity,
                        scope={k: health[k] for k in ("account_id", "instance_id", "generation")},
                        method=method, args=[] if payload is None else [json.dumps(payload)])
            with closing(http.client.HTTPConnection("127.0.0.1", int(env["RSRS_RPC_PORT"]), timeout=90)) as conn:
                conn.request("POST", "/api/rpc", json.dumps(body),
                             {"Content-Type":"application/json", "Authorization":"Bearer " + env["RSRS_RPC_TOKEN"]})
                reply = conn.getresponse()
                raw = reply.read()
                assert reply.status == 200, (method, reply.status, raw)
                result = json.loads(raw)
            assert result["ok"], result
            print("RPC", method, "ok", flush=True)
            return result["envelope"]["summary"]

        def rpc_switch(model):
            pending = rpc("model.switch", dict(model=model, backend="onnx", engine="cpu", variant="quantized"))
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                state = rpc("model.progress")["switch"]
                if state.get("id") == pending["id"] and state["state"] != "pending":
                    assert state["state"] == "ready", state
                    return
                time.sleep(0.1)
            raise TimeoutError("RPC model switch did not finish")

        files = {}
        for model in ("keyless-a", "keyless-b"):
            files[model] = data / (model + ".onnx")
            profile = dict(id=model, embedding=dict(model_id=model, revision="local-r1", dimensions=4,
                           max_tokens=32, pooling="sentence_embedding", normalize=True, query_prefix="",
                           document_prefix="", pad_token_id=0, pad_to_max_tokens=False),
                           onnx=dict(input_ids="input_ids", output="embedding"),
                           weights=resource(files[model], weights),
                           tokenizer=resource(data / (model + "-tokenizer.json"), tokenizer))
            rpc("model.configure", dict(model_profile=profile))
            probe = rpc("model.probe", dict(model=model, variant="quantized", engine="cpu"))
            assert probe["ok"], probe
            assert probe["execution_provider"] != "deterministic_test", probe
            assert probe["dimensions"] == 4, probe
            print("Native probe", model, probe.get("execution_provider"), flush=True)

        wait(api, api("POST", "models/switch", 202, dict(model_id="keyless-a")))
        print("REST shadow completed without credentials", flush=True)
        first = generation(api)
        memory = api("POST", "memories", 201, dict(title="Keyless switch", content="Persistent local source", category="context"))
        item_path = "memories/" + memory["id"]
        before = api("GET", item_path)
        wait(api, api("POST", "models/switch", 202, dict(model_id="keyless-a")))
        assert generation(api) == first
        assert api("GET", item_path) == before
        print("REST non-shadow completed; generation and source retained", flush=True)
        rpc_switch("keyless-b")
        second = generation(api)
        assert first != second
        print("RPC shadow completed without credentials", flush=True)
        rpc_switch("keyless-b")
        assert generation(api) == second
        assert api("GET", item_path) == before
        print("RPC non-shadow completed; generation and source retained", flush=True)
        saved = files["keyless-b"].with_suffix(".saved")
        files["keyless-b"].rename(saved)
        try:
            api("POST", "models/switch", 409, dict(model_id="keyless-b"))
            assert generation(api) == second
            assert api("GET", item_path) == before
            print("Unavailable assets refused; generation and source retained", flush=True)
        finally:
            saved.rename(files["keyless-b"])
        assert not (data / "session.json").exists()
    with preview.runtime(binary, data) as (api, health, env):
        assert health["readiness"]["local"] == "ready", health
        assert generation(api) == second
        assert api("GET", item_path) == before
        wait(api, api("POST", "models/switch", 202, dict(model_id="keyless-b")))
        assert generation(api) == second
        assert not (data / "session.json").exists()
        print("Cold restart non-shadow completed without credentials", flush=True)
