import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildInstallerManifest, checkMirrors, probeOriginRange, refreshManifestMirrors, runCli } from "./installer-manifest.mjs";

const samplePayload = Buffer.concat([Buffer.from("MZ-respire-synthetic-binary-"), Buffer.alloc(70000, 0x41)]);
const sampleHex = createHash("sha256").update(samplePayload).digest("hex");
const sampleB64 = Buffer.from(sampleHex, "hex").toString("base64");
const sampleRangeHex = createHash("sha256").update(samplePayload.subarray(0, 65536)).digest("hex");

function makeClientUpdates(channel = "stable") {
  const version = channel === "dev" ? "2.0.0-dev.1" : "2.0.0";
  return {
    schemaVersion: 1,
    [channel]: {
      version,
      publishedAt: "2026-12-15T00:00:00Z",
      artifacts: [
        {
          filename: "respire-windows-amd64.exe",
          url: `https://github.com/risense-ai/respire/releases/download/client2-v${version}/respire-windows-amd64.exe`,
          size: samplePayload.length,
          sha256: sampleB64,
        },
      ],
    },
  };
}

test("buildInstallerManifest is deterministic and refreshManifestMirrors preserves installer sizes", () => {
  const sums = `${sampleHex}  respire-windows-amd64.exe\n${sampleHex}  respire-windows-amd64-setup.exe\n`;
  const input = {
    clientUpdates: makeClientUpdates("stable"),
    sha256sumsText: sums,
    distSizes: { "respire-windows-amd64.exe": samplePayload.length, "respire-windows-amd64-setup.exe": 1234 },
    mirrors: [{ id: "m1", prefix: "https://mirror.example.com/" }],
  };
  const first = buildInstallerManifest(input);
  const second = buildInstallerManifest(input);
  assert.deepEqual(first, second);
  assert.equal(first.schemaVersion, 1);
  assert.equal(first.channel, "stable");
  assert.equal(first.tag, "client2-v2.0.0");
  assert.equal(first.targets["windows-amd64"].sha256, sampleHex);
  assert.equal(first.installers["windows-amd64"].size, 1234);
  assert.deepEqual(first.mirrors, [{ id: "m1", prefix: "https://mirror.example.com" }]);

  const refreshed = refreshManifestMirrors(first, [{ id: "m2", prefix: "https://m2.example.com/" }]);
  assert.equal(refreshed.installers["windows-amd64"].size, 1234);
  assert.deepEqual(refreshed.mirrors, [{ id: "m2", prefix: "https://m2.example.com" }]);

  assert.throws(() => buildInstallerManifest({ clientUpdates: { schemaVersion: 2 }, sha256sumsText: sums }), /schemaVersion/);
  assert.throws(() => buildInstallerManifest({
    clientUpdates: makeClientUpdates("dev"),
    sha256sumsText: `${"0".repeat(64)}  respire-windows-amd64.exe\n`,
  }), /mismatch/);
  assert.throws(() => buildInstallerManifest({
    clientUpdates: makeClientUpdates("stable"),
    sha256sumsText: sums,
    mirrors: [{ id: "bad", prefix: "http://insecure.example.com" }],
  }), /Invalid mirror prefix/);
});

test("Python update manifest keeps six artifacts and supplies verified Windows installers", async t => {
  const dir = await mkdtemp(join(tmpdir(), "client-update-manifest-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const names = [
    "respire-windows-amd64.exe", "respire-windows-arm64.exe",
    "respire-darwin-amd64.zip", "respire-darwin-arm64.zip",
    "respire-linux-amd64.tar.gz", "respire-linux-arm64.tar.gz",
    "respire-windows-amd64-setup.exe", "respire-windows-arm64-setup.exe",
    "respire-darwin-arm64.dmg",
  ];
  const distSizes = {};
  const sums = [];
  for (const name of names) {
    const payload = Buffer.from(`synthetic bytes for ${name}`);
    await writeFile(join(dir, name), payload);
    distSizes[name] = payload.length;
    sums.push(`${createHash("sha256").update(payload).digest("hex")}  ${name}`);
  }
  const sha256sumsText = sums.join("\n") + "\n";
  await writeFile(join(dir, "SHA256SUMS"), sha256sumsText);
  const notes = join(dir, "notes.txt");
  await writeFile(notes, "Synthetic release notes");
  for (const version of ["3.0.0", "3.0.0-dev.1"]) {
    const output = join(dir, "client-updates.json");
    const result = spawnSync("python", ["apps/client2/scripts/update-manifest.py", `client2-v${version}`, dir, notes, output], { encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr || result.error?.message);
    const clientUpdates = JSON.parse(await readFile(output, "utf8"));
    const release = clientUpdates.stable ?? clientUpdates.dev;
    assert.equal(release.artifacts.length, 6);
    assert.deepEqual(release.installers.map(item => item.filename), names.slice(6, 8));
    const input = { clientUpdates, sha256sumsText, distSizes };
    const manifest = buildInstallerManifest(input);
    assert.equal(Object.keys(manifest.targets).length, 6);
    for (const arch of ["amd64", "arm64"]) {
      const item = release.installers.find(item => item.filename.includes(arch));
      assert.deepEqual(manifest.installers[`windows-${arch}`], { ...item, sha256: Buffer.from(item.sha256, "base64").toString("hex") });
    }
    for (const [field, value, pattern] of [
      ["sha256", sampleB64, /mismatch/],
      ["size", 1, /size mismatch/],
      ["url", "https://example.com/foreign.exe", /Invalid installer URL/],
    ]) {
      const invalid = structuredClone(clientUpdates);
      (invalid.stable ?? invalid.dev).installers[0][field] = value;
      assert.throws(() => buildInstallerManifest({ ...input, clientUpdates: invalid }), pattern);
    }
    const duplicate = structuredClone(clientUpdates);
    const installers = (duplicate.stable ?? duplicate.dev).installers;
    installers.push(installers[0]);
    assert.throws(() => buildInstallerManifest({ ...input, clientUpdates: duplicate }), /duplicate installer/);
  }
});

test("probeOriginRange fails closed on truncated origin and checkMirrors enforces 64 KiB Range integrity", async t => {
  const seenRanges = [];
  const server = createServer((req, res) => {
    seenRanges.push(req.headers.range);
    if (req.url.startsWith("/origin-ok")) {
      res.writeHead(206, { "content-type": "application/octet-stream" });
      res.end(samplePayload.subarray(0, 65536));
    } else if (req.url.startsWith("/origin-short")) {
      res.writeHead(206, { "content-type": "application/octet-stream" });
      res.end(Buffer.from("MZ"));
    } else if (req.url.startsWith("/fast/")) {
      res.writeHead(206, { "content-type": "application/octet-stream" });
      res.end(samplePayload.subarray(0, 65536));
    } else if (req.url.startsWith("/slow/")) {
      setTimeout(() => {
        res.writeHead(200, { "content-type": "application/octet-stream" });
        res.end(samplePayload);
      }, 60);
    } else if (req.url.startsWith("/short-mirror/")) {
      res.writeHead(206, { "content-type": "application/octet-stream" });
      res.end(Buffer.from("MZ"));
    } else if (req.url.startsWith("/html-ct/")) {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      res.end("<html>error</html>");
    } else if (req.url.startsWith("/html-body/")) {
      res.writeHead(200, { "content-type": "application/octet-stream" });
      res.end("<!DOCTYPE html><html>hijacked</html>");
    } else if (req.url.startsWith("/corrupt/")) {
      res.writeHead(206, { "content-type": "application/octet-stream" });
      res.end(Buffer.alloc(65536, 0x42));
    } else if (req.url.startsWith("/bad-status/")) {
      res.writeHead(502);
      res.end("bad gateway");
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const { port } = server.address();
  const base = `https://127.0.0.1:${port}`;
  const localFetch = (url, init) => fetch(url.replace("https://127.0.0.1:", "http://127.0.0.1:"), init);

  const origin = await probeOriginRange({
    targetUrl: `${base}/origin-ok`,
    totalSize: samplePayload.length,
    fetchImpl: localFetch,
  });
  assert.equal(origin.expectedBytes, 65536);
  assert.equal(origin.expectedSha256, sampleRangeHex);

  await assert.rejects(() => probeOriginRange({
    targetUrl: `${base}/origin-short`,
    totalSize: samplePayload.length,
    fetchImpl: localFetch,
  }), /truncated/);

  const targetUrl = "https://github.com/risense-ai/respire/releases/download/client2-v2.0.0/respire-windows-amd64.exe";
  const mirrors = [
    { id: "slow", prefix: `${base}/slow` },
    { id: "short", prefix: `${base}/short-mirror` },
    { id: "html-ct", prefix: `${base}/html-ct` },
    { id: "html-body", prefix: `${base}/html-body` },
    { id: "corrupt", prefix: `${base}/corrupt` },
    { id: "bad-status", prefix: `${base}/bad-status` },
    { id: "hang", prefix: `${base}/hang` },
    { id: "fast", prefix: `${base}/fast` },
  ];
  const { healthy, excluded } = await checkMirrors({
    mirrors,
    targetUrl,
    expectedSha256: origin.expectedSha256,
    expectedBytes: origin.expectedBytes,
    timeoutMs: 250,
    fetchImpl: localFetch,
  });
  assert.deepEqual(healthy.map(m => m.id), ["fast", "slow"]);
  assert.equal(excluded.find(e => e.id === "short")?.reason, "truncated_body");
  assert.equal(excluded.find(e => e.id === "html-ct")?.reason, "html_content_type");
  assert.equal(excluded.find(e => e.id === "html-body")?.reason, "html_body");
  assert.equal(excluded.find(e => e.id === "corrupt")?.reason, "digest_mismatch");
  assert.equal(excluded.find(e => e.id === "bad-status")?.reason, "http_502");
  assert.equal(excluded.find(e => e.id === "hang")?.reason, "timeout");
  assert.ok(seenRanges.length >= 9 && seenRanges.every(r => r === "bytes=0-65535"));

  const dir = await mkdtemp(join(tmpdir(), "installer-manifest-cli-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const manifestPath = join(dir, "installer-manifest.json");
  const mirrorsPath = join(dir, "mirrors.json");
  const initialManifest = {
    schemaVersion: 1,
    channel: "stable",
    version: "2.0.0",
    publishedAt: "2026-12-15T00:00:00Z",
    mirrors: [{ id: "existing", prefix: "https://existing.example.com/" }],
    targets: {
      "windows-amd64": {
        url: `${base}/origin-ok`,
        sha256: sampleHex,
        size: samplePayload.length,
        kind: "setup",
      },
    },
  };
  const initialJson = JSON.stringify(initialManifest, null, 2) + "\n";
  await writeFile(manifestPath, initialJson, "utf8");
  await writeFile(mirrorsPath, JSON.stringify({ mirrors: [{ id: "bad", prefix: `${base}/bad-status` }] }), "utf8");
  await assert.rejects(
    () => runCli(["refresh-mirrors", "--manifest", manifestPath, "--mirrors", mirrorsPath, "--output", manifestPath], { fetchImpl: localFetch }),
    /No healthy mirrors/,
  );
  assert.equal(await readFile(manifestPath, "utf8"), initialJson);
});
