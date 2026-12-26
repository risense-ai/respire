import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const parent = join(root, "target");
await mkdir(parent, { recursive: true });
const profile = await mkdtemp(join(parent, "issue339-health-"));
const binary = resolve(process.env.RSRS_TEST_RUNTIME_BINARY || join(root, "target/issue339/debug", process.platform === "win32" ? "rsrs-runtime.exe" : "rsrs-runtime"));
const socket = createServer();
await new Promise(resolve => socket.listen(0, "127.0.0.1", resolve));
const port = socket.address().port;
await new Promise(resolve => socket.close(resolve));
const env = { ...process.env };
for (const key of Object.keys(env)) {
  if (/^(RSRS_|RESPIRE_|ONEMEMORY_)/.test(key)) delete env[key];
}
const token = "synthetic-issue339-health-only-token";
Object.assign(env, { RSRS_DATA_DIR: profile, RSRS_RPC_TOKEN: token,
  HOME: profile, USERPROFILE: profile, APPDATA: profile, LOCALAPPDATA: profile,
  XDG_CONFIG_HOME: profile, XDG_DATA_HOME: profile, XDG_CACHE_HOME: profile });
const child = spawn(binary, ["serve", "--foreground", "--port", String(port), "--data-dir", profile],
  { env, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
let stderr = "";
child.stderr.on("data", bytes => { stderr = (stderr + bytes).slice(-4000); });
child.stdout.resume();
let exited = false;
let spawnError;
const closed = new Promise(resolve => {
  child.once("error", error => { spawnError = error; exited = true; resolve(); });
  child.once("exit", () => { exited = true; resolve(); });
});
const base = `http://127.0.0.1:${port}`;
const read = async path => {
  const response = await fetch(base + path, { headers: { authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(2000) });
  assert.equal(response.status, 200, `${path}: ${await response.clone().text()}`);
  return response.json();
};
try {
  const deadline = Date.now() + 15000;
  let health;
  while (!health) {
    if (spawnError) throw spawnError;
    if (exited) throw new Error(`Runtime exited before health: ${stderr}`);
    try { health = await read("/v1/health"); } catch (error) {
      if (Date.now() >= deadline) throw error;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
  }
  assert.equal(health.store_ready, false);
  assert.equal(health.inference.last_inference_unix, null);
  for (let index = 0; index < 10; index++) {
    for (const path of ["/v1/health", "/api/health"]) {
      const snapshot = await read(path);
      assert.equal(snapshot.inference.last_inference_unix, null);
      assert.equal(snapshot.inference.worker_pid, undefined);
    }
  }
  console.log("real HTTP: health=200 last_inference_unix=null store_ready=false reads=20 worker_started=false");
} finally {
  if (!exited) child.kill();
  await closed;
  assert.equal(dirname(profile), parent);
  await rm(profile, { recursive: true, force: true });
}
