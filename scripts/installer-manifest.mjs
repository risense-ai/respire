#!/usr/bin/env node
import { createHash } from "node:crypto";
import { readFile, stat, writeFile } from "node:fs/promises";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

const DEFAULT_RANGE_BYTES = 65536;
const DEFAULT_TIMEOUT_MS = 8000;
const TARGET_RE = /^respire-(windows|darwin|linux)-(amd64|arm64)\.(exe|zip|tar\.gz)$/;
const INSTALLER_RE = /^respire-(windows|darwin)-(amd64|arm64)(?:-setup\.exe|\.dmg)$/;
const HEX64_RE = /^[0-9a-f]{64}$/;

export function normalizeMirrorPrefix(raw) {
  if (typeof raw !== "string" || !raw.trim()) throw new Error("Mirror prefix must be a non-empty string");
  const url = new URL(raw.trim());
  if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash) {
    throw new Error(`Invalid mirror prefix: ${raw}`);
  }
  return url.toString().replace(/\/+$/, "");
}

export function validateMirrors(mirrors) {
  if (!Array.isArray(mirrors)) throw new Error("mirrors must be an array");
  const seen = new Set();
  return mirrors.map((entry, idx) => {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      throw new Error(`Invalid mirror entry at index ${idx}`);
    }
    const id = typeof entry.id === "string" ? entry.id.trim() : "";
    if (!id || !/^[a-z0-9._-]+$/i.test(id) || seen.has(id)) {
      throw new Error(`Invalid or duplicate mirror id: ${String(entry.id)}`);
    }
    seen.add(id);
    return { id, prefix: normalizeMirrorPrefix(entry.prefix) };
  });
}

export function parseSha256Sums(text) {
  if (typeof text !== "string" || !text.trim()) throw new Error("SHA256SUMS is empty");
  const map = new Map();
  for (const line of text.trim().split(/\r?\n/)) {
    const match = /^([0-9a-fA-F]{64})\s+\*?([^\s/\\]+)$/.exec(line.trim());
    if (!match) throw new Error(`Invalid SHA256SUMS line: ${line}`);
    const [, digest, filename] = match;
    if (basename(filename) !== filename || map.has(filename)) {
      throw new Error(`Duplicate or unsafe SHA256SUMS filename: ${filename}`);
    }
    map.set(filename, digest.toLowerCase());
  }
  return map;
}

function base64ToHexSha256(b64, filename) {
  if (typeof b64 !== "string" || !b64.trim()) throw new Error(`Missing sha256 for ${filename}`);
  const buf = Buffer.from(b64.trim(), "base64");
  const hex = buf.toString("hex");
  if (buf.length !== 32 || !HEX64_RE.test(hex)) throw new Error(`Invalid base64 sha256 for ${filename}`);
  return hex;
}

export function buildInstallerManifest({
  clientUpdates,
  sha256sumsText,
  distSizes = {},
  mirrors = [],
  tag,
  repo = "risense-ai/respire",
}) {
  if (!clientUpdates || typeof clientUpdates !== "object" || Array.isArray(clientUpdates)) {
    throw new Error("Invalid client-updates.json object");
  }
  if (clientUpdates.schemaVersion !== 1) {
    throw new Error(`Unsupported client-updates schemaVersion: ${String(clientUpdates.schemaVersion)}`);
  }
  const channel = clientUpdates.stable ? "stable" : clientUpdates.dev ? "dev" : null;
  if (!channel) throw new Error("client-updates.json missing stable or dev channel");
  const release = clientUpdates[channel];
  if (!release || typeof release.version !== "string" || !release.version.trim() || !Array.isArray(release.artifacts) || !release.artifacts.length) {
    throw new Error(`Invalid ${channel} release metadata in client-updates.json`);
  }
  if (typeof release.publishedAt !== "string" || !release.publishedAt.trim()) {
    throw new Error(`Missing publishedAt for ${channel} release in client-updates.json`);
  }
  const resolvedTag = tag || `client2-v${release.version}`;
  const sums = parseSha256Sums(sha256sumsText);
  const targets = {};

  for (const artifact of release.artifacts) {
    if (!artifact || typeof artifact.filename !== "string" || basename(artifact.filename) !== artifact.filename) {
      throw new Error("Invalid artifact filename in client-updates.json");
    }
    const targetMatch = TARGET_RE.exec(artifact.filename);
    if (!targetMatch) throw new Error(`Unexpected artifact filename: ${artifact.filename}`);
    const [, osName, arch] = targetMatch;
    if (typeof artifact.url !== "string" || !artifact.url.startsWith("https://")) {
      throw new Error(`Invalid artifact URL for ${artifact.filename}`);
    }
    if (!Number.isSafeInteger(artifact.size) || artifact.size <= 0) {
      throw new Error(`Invalid artifact size for ${artifact.filename}`);
    }
    const hexDigest = base64ToHexSha256(artifact.sha256, artifact.filename);
    const sumDigest = sums.get(artifact.filename);
    if (!sumDigest || sumDigest !== hexDigest) {
      throw new Error(`SHA256SUMS mismatch for ${artifact.filename}`);
    }
    if (distSizes[artifact.filename] !== undefined && distSizes[artifact.filename] !== artifact.size) {
      throw new Error(`File size mismatch for ${artifact.filename}`);
    }
    targets[`${osName}-${arch}`] = {
      filename: artifact.filename,
      url: artifact.url,
      size: artifact.size,
      sha256: hexDigest,
    };
  }

  if (release.installers !== undefined) {
    if (!Array.isArray(release.installers)) throw new Error("Invalid installers in client-updates.json");
    const seen = new Set();
    for (const artifact of release.installers) {
      const filename = artifact?.filename;
      if (typeof filename !== "string" || !/^respire-windows-(amd64|arm64)-setup\.exe$/.test(filename) || seen.has(filename)) {
        throw new Error(`Invalid or duplicate installer filename: ${String(filename)}`);
      }
      seen.add(filename);
      if (artifact.url !== `https://github.com/${repo}/releases/download/${resolvedTag}/${filename}`) {
        throw new Error(`Invalid installer URL for ${filename}`);
      }
      if (!Number.isSafeInteger(artifact.size) || artifact.size <= 0 || artifact.size > 512 * 1024 * 1024) {
        throw new Error(`Invalid installer size for ${filename}`);
      }
      if (base64ToHexSha256(artifact.sha256, filename) !== sums.get(filename)) {
        throw new Error(`SHA256SUMS mismatch for ${filename}`);
      }
      if (distSizes[filename] !== undefined && distSizes[filename] !== artifact.size) {
        throw new Error(`File size mismatch for ${filename}`);
      }
    }
  }

  const installers = {};
  for (const [filename, digest] of [...sums.entries()].sort(([a], [b]) => a.localeCompare(b))) {
    const instMatch = INSTALLER_RE.exec(filename);
    if (!instMatch) continue;
    const [, osName, arch] = instMatch;
    const size = distSizes[filename] ?? release.installers?.find(artifact => artifact.filename === filename)?.size;
    if (size !== undefined && (!Number.isSafeInteger(size) || size <= 0)) {
      throw new Error(`Invalid installer size for ${filename}`);
    }
    installers[`${osName}-${arch}`] = {
      filename,
      url: `https://github.com/${repo}/releases/download/${resolvedTag}/${filename}`,
      ...(size !== undefined ? { size } : {}),
      sha256: digest,
    };
  }

  return {
    schemaVersion: 1,
    tag: resolvedTag,
    version: release.version,
    channel,
    repo,
    publishedAt: release.publishedAt,
    targets,
    ...(Object.keys(installers).length ? { installers } : {}),
    mirrors: validateMirrors(mirrors),
  };
}

export function refreshManifestMirrors(manifest, mirrors) {
  if (!manifest || typeof manifest !== "object" || manifest.schemaVersion !== 1 || !manifest.targets) {
    throw new Error("Invalid existing installer-manifest.json");
  }
  return {
    ...manifest,
    mirrors: validateMirrors(mirrors),
  };
}

function isHtmlBuffer(buf) {
  const head = buf.subarray(0, 256).toString("utf8").trimStart().toLowerCase();
  return head.startsWith("<!doctype html") || head.startsWith("<html");
}

async function readBoundedBytes(response, maxBytes) {
  if (!response.body) return Buffer.from(await response.arrayBuffer()).subarray(0, maxBytes);
  const reader = response.body.getReader();
  const chunks = [];
  let total = 0;
  try {
    while (total < maxBytes) {
      const { value, done } = await reader.read();
      if (done) break;
      const buf = Buffer.from(value);
      const remaining = maxBytes - total;
      chunks.push(buf.length > remaining ? buf.subarray(0, remaining) : buf);
      total += Math.min(buf.length, remaining);
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
  return Buffer.concat(chunks, total);
}

export async function probeMirror({
  mirror,
  targetUrl,
  expectedSha256,
  expectedBytes = DEFAULT_RANGE_BYTES,
  timeoutMs = DEFAULT_TIMEOUT_MS,
  fetchImpl = fetch,
}) {
  const normalizedPrefix = normalizeMirrorPrefix(mirror.prefix);
  const maxBytes = Math.min(expectedBytes, DEFAULT_RANGE_BYTES);
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) {
    throw new Error(`Invalid expectedBytes: ${String(expectedBytes)}`);
  }
  const probeUrl = `${normalizedPrefix}/${targetUrl}`;
  const started = performance.now();
  try {
    const response = await fetchImpl(probeUrl, {
      method: "GET",
      headers: {
        Range: `bytes=0-${maxBytes - 1}`,
        "Accept-Encoding": "identity",
      },
      redirect: "follow",
      signal: AbortSignal.timeout(timeoutMs),
    });
    if (response.status !== 200 && response.status !== 206) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: `http_${response.status}` };
    }
    const contentType = (response.headers.get("content-type") || "").toLowerCase();
    if (contentType.includes("text/html")) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: "html_content_type" };
    }
    const body = await readBoundedBytes(response, maxBytes);
    if (!body.length) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: "empty_body" };
    }
    if (isHtmlBuffer(body)) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: "html_body" };
    }
    if (body.length < maxBytes) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: "truncated_body" };
    }
    const actualSha256 = createHash("sha256").update(body).digest("hex");
    if (expectedSha256 && actualSha256 !== expectedSha256.toLowerCase()) {
      return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason: "digest_mismatch" };
    }
    return {
      ok: true,
      id: mirror.id,
      prefix: normalizedPrefix,
      status: response.status,
      latencyMs: Math.round(performance.now() - started),
      bytes: body.length,
      sha256: actualSha256,
    };
  } catch (error) {
    const reason = error?.name === "TimeoutError" || error?.name === "AbortError" ? "timeout" : "network_error";
    return { ok: false, id: mirror.id, prefix: normalizedPrefix, reason };
  }
}

export async function checkMirrors({
  mirrors,
  targetUrl,
  expectedSha256,
  expectedBytes = DEFAULT_RANGE_BYTES,
  timeoutMs = DEFAULT_TIMEOUT_MS,
  concurrency = 4,
  fetchImpl = fetch,
}) {
  const validated = validateMirrors(mirrors);
  const results = new Array(validated.length);
  let cursor = 0;
  const workers = Array.from({ length: Math.min(concurrency, Math.max(1, validated.length)) }, async () => {
    while (cursor < validated.length) {
      const idx = cursor++;
      results[idx] = await probeMirror({
        mirror: validated[idx],
        targetUrl,
        expectedSha256,
        expectedBytes,
        timeoutMs,
        fetchImpl,
      });
    }
  });
  await Promise.all(workers);

  const healthy = results
    .filter(r => r.ok)
    .sort((a, b) => a.latencyMs - b.latencyMs || a.id.localeCompare(b.id))
    .map(({ id, prefix, latencyMs, status }) => ({ id, prefix, latencyMs, status }));
  const excluded = results
    .filter(r => !r.ok)
    .map(({ id, prefix, reason }) => ({ id, prefix, reason }));
  return { healthy, excluded };
}

export async function probeOriginRange({ targetUrl, totalSize, timeoutMs = DEFAULT_TIMEOUT_MS, fetchImpl = fetch }) {
  const expectedBytes = Math.min(totalSize, DEFAULT_RANGE_BYTES);
  if (!Number.isSafeInteger(expectedBytes) || expectedBytes <= 0) {
    throw new Error(`Invalid target size: ${String(totalSize)}`);
  }
  const res = await fetchImpl(targetUrl, {
    headers: { Range: `bytes=0-${expectedBytes - 1}`, "Accept-Encoding": "identity" },
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (res.status !== 200 && res.status !== 206) {
    throw new Error(`Authoritative origin probe failed: HTTP ${res.status}`);
  }
  const bytes = await readBoundedBytes(res, expectedBytes);
  if (bytes.length !== expectedBytes) {
    throw new Error(`Authoritative origin probe truncated: expected ${expectedBytes} bytes, got ${bytes.length}`);
  }
  return {
    expectedBytes,
    expectedSha256: createHash("sha256").update(bytes).digest("hex"),
  };
}

function parseFlags(argv) {
  const flags = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i];
    const value = argv[i + 1];
    if (!key?.startsWith("--") || value === undefined) {
      throw new Error(`Invalid argument pair near ${String(key)}`);
    }
    flags[key.slice(2)] = value;
  }
  return flags;
}

export async function runCli(argv, { fetchImpl = fetch } = {}) {
  const [subcommand, ...rest] = argv;
  const flags = parseFlags(rest);
  if (subcommand === "generate") {
    const distDir = flags.dist;
    const updatesPath = flags["client-updates"] || join(distDir, "client-updates.json");
    const sumsPath = flags.sha256sums || join(distDir, "SHA256SUMS");
    const mirrorsPath = flags.mirrors;
    const outPath = flags.output;
    if (!updatesPath || !sumsPath || !mirrorsPath || !outPath) {
      throw new Error("Usage: generate --client-updates <path> --sha256sums <path> --mirrors <path> --output <path> [--dist <dir>] [--tag <tag>]");
    }
    const clientUpdates = JSON.parse(await readFile(updatesPath, "utf8"));
    const sha256sumsText = await readFile(sumsPath, "utf8");
    const mirrorsDoc = JSON.parse(await readFile(mirrorsPath, "utf8"));
    const sums = parseSha256Sums(sha256sumsText);
    const distSizes = {};
    if (distDir) {
      for (const name of sums.keys()) {
        try { distSizes[name] = (await stat(join(distDir, name))).size; } catch { /* optional */ }
      }
    }
    const manifest = buildInstallerManifest({
      clientUpdates,
      sha256sumsText,
      distSizes,
      mirrors: mirrorsDoc.mirrors ?? [],
      tag: flags.tag,
    });
    await writeFile(outPath, JSON.stringify(manifest, null, 2) + "\n", "utf8");
    return;
  }
  if (subcommand === "refresh-mirrors") {
    const manifest = JSON.parse(await readFile(flags.manifest, "utf8"));
    const mirrorsDoc = JSON.parse(await readFile(flags.mirrors, "utf8"));
    const firstTarget = Object.values(manifest.targets ?? {})[0];
    if (!firstTarget?.url || !firstTarget?.size) {
      throw new Error("Existing installer-manifest.json missing targets");
    }
    const { expectedBytes, expectedSha256 } = await probeOriginRange({
      targetUrl: firstTarget.url,
      totalSize: firstTarget.size,
      fetchImpl,
    });
    const { healthy } = await checkMirrors({
      mirrors: mirrorsDoc.mirrors ?? [],
      targetUrl: firstTarget.url,
      expectedSha256,
      expectedBytes,
      fetchImpl,
    });
    if (!healthy.length) {
      throw new Error("No healthy mirrors; refusing to overwrite installer-manifest.json");
    }
    const refreshed = refreshManifestMirrors(
      manifest,
      healthy.map(({ id, prefix }) => ({ id, prefix })),
    );
    await writeFile(flags.output, JSON.stringify(refreshed, null, 2) + "\n", "utf8");
    return;
  }
  throw new Error(`Unknown subcommand: ${String(subcommand)}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  runCli(process.argv.slice(2)).catch(err => {
    console.error(err.message);
    process.exit(1);
  });
}
