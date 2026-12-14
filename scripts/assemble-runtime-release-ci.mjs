import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {execFileSync} from "node:child_process";
import {lstat, open, readdir, realpath} from "node:fs/promises";
import {dirname, isAbsolute, join, relative, resolve, sep} from "node:path";
import {pathToFileURL} from "node:url";
import {finalizeComponent} from "./finalize-component-receipt.mjs";
import {readWorkflowEvent, workflowIdentity} from "./assemble-component-ci.mjs";
import {expectedReleaseAssets, localFanoutPlan, parseComponentTag} from "./component-release-plan.mjs";

const profiles = {
  "windows-x64": ["x86_64-pc-windows-msvc", "Windows", "x64"],
  "windows-arm64": ["aarch64-pc-windows-msvc", "Windows", "arm64"],
  "linux-gnu-x64": ["x86_64-unknown-linux-gnu", "Linux", "x64", "adjacent-dynamic"],
  "linux-gnu-arm64": ["aarch64-unknown-linux-gnu", "Linux", "arm64", "adjacent-dynamic"],
  "macos-intel": ["x86_64-apple-darwin", "macOS", "x64", "adjacent-dynamic"],
  "macos-arm64": ["aarch64-apple-darwin", "macOS", "arm64"],
};
const cases = {
  "runtime.host-control-no-wall-clock-deadline": ["delayed-input-survives-and-closed-input-is-rejected"],
  "runtime.client-json-bad-config": ["scoped-structured-invalid-config-envelope",
    "invalid-client-config-bytes-preserved", "inference-settings-preserved-on-rejection",
    "scoped-recovery-preserves-inference-settings"],
  "runtime.remember-result": ["recover-original-receipt-and-read-back-without-replay"],
  "runtime.stop-clean-drained": ["standalone-stop-accepted", "standalone-normal-exit",
    "standalone-identity-bound-final-drained-receipt", "standalone-listener-closed-after-exit"],
  "runtime.mcp-initialize-tools-list": ["initialize", "tools/list", "tools/call:memory_status", "same-process-after-call"],
};
const coverage = Object.entries(cases).flatMap(([name, items])=>items.map(item=>name + ":" + item)).sort();
const hash = /^[a-f0-9]{64}$(?![\s\S])/;

async function directory(path) {
  assert(isAbsolute(path), "Expected an absolute directory");
  const exact = await realpath(path);
  assert.equal(exact, resolve(path), "Directory redirects outside reviewed input");
  assert((await lstat(exact)).isDirectory(), "Expected a direct directory");
  return exact;
}

function below(parent, child) {
  const name = relative(parent, child);
  return name !== "" && name !== ".." && !name.startsWith(".." + sep) && !isAbsolute(name);
}

function namesFor(target) {
  return [`rsrs-runtime-${target}${target.endsWith("windows-msvc") ? ".exe" : ""}`,
    `rsrs-runtime-${target}.tar.gz`, `runtime-build-${target}.json`].sort();
}

async function exactNames(path, expected) {
  assert.deepEqual((await readdir(path)).sort(), [...expected].sort(), "Incomplete or unexpected native input set");
}

function smokeEvidence(report, lane, tag, provenance, names) {
  const [target, os, arch, loader] = profiles[lane];
  assert.equal(report.schema, 1, "Unsupported native receipt schema");
  assert.equal(report.mode, "dry-run", "Native receipt must be dry-run only");
  for (const [key, value] of Object.entries({...provenance, target, tag})) {
    assert.equal(report[key], value, "Native receipt identity mismatch: " + key);
  }
  // On musl the Rust process is built for the musl target on a native GNU host.
  const rustHost = target.replace(/-musl$/, "-gnu");
  assert.deepEqual(report.native_identity,
    {runner_os: os, runner_arch: arch.toUpperCase(), node_arch: arch, rust_host: rustHost},
    "Native host identity differs");
  if (loader) assert.equal(report.native_loader, loader, "Native loader policy differs");
  else if (os === "macOS") assert(["static", "adjacent-dynamic"].includes(report.native_loader));
  else assert.equal(report.native_loader, undefined, "Unexpected Windows loader receipt");
  if (os === "Linux" || lane === "macos-intel") {
    assert(hash.test(report.provider_archive_sha256 ?? ""), "Missing reviewed provider archive digest");
    if (lane.startsWith("linux-gnu")) assert.equal(report.provider_archive_sha256,
      "769d1d3ea8ab6cd69f737c9dd4d4462aa4ad0ccfa106eaf506efc40d7bead5db",
      "GNU provider differs from prepare-gnu-ort.sh");
  }
  if (lane === "macos-intel") {
    assert.equal(report.provider_archive_sha256, "9c32108e9a1c78b090a95c2a219f244dd5f067d4caf68fb0f967103f3f20839c");
    const proof = report.packaged_inference;
    assert.equal(proof?.scope, "packaged-runtime-offline-intel-inference");
    assert.equal(proof.source, provenance.source);
    assert.equal(proof.run_id, provenance.run_id);
    assert.equal(proof.attempt, provenance.run_attempt);
    assert.equal(proof.selected, "CPU");
    assert.equal(proof.dimensions, 4);
    assert(Number.isFinite(proof.cosine) && proof.cosine >= 0.99 && proof.cosine <= 1.001);
    assert.equal(proof.loaded_provider_sha256, "2d2306de2ea691044b0afa552d1b8ffb0e51baee3172d0988be587f0b68f27a0");
    assert.equal(proof.fixture_sha256, "291f57d2f44100a02bf83ed0339318e399f6d4d9fb5f2bea536e481824dd8a2d");
    assert.equal(proof.tokenizer_sha256, "849c6e6797d8fe1b0b78f1fef1357d33c0d76b58c258c52be9fd1815aa59ac5a");
    assert.equal(proof.binary_sha256, report.artifact_sha256["rsrs-runtime-x86_64-apple-darwin"]);
    assert.equal(proof.archive_sha256, report.artifact_sha256["rsrs-runtime-x86_64-apple-darwin.tar.gz"]);
  }
  assert.deepEqual(Object.keys(report.artifact_sha256 ?? {}).sort(), names, "Native receipt asset set differs");
  assert(Object.values(report.artifact_sha256).every(value=>typeof value === "string" && hash.test(value)),
    "Native receipt has invalid artifact digest");
  const entries = report.packaged_native_smoke?.case_results;
  assert.equal(report.packaged_native_smoke?.passed, true, "Native packaged smoke failed");
  assert(Array.isArray(entries) && entries.length === coverage.length, "Incomplete native smoke cases");
  assert(entries.every(entry=>entry?.status === "passed"), "Native packaged smoke case failed");
  assert.deepEqual(entries.map(entry=>entry.test_id + ":" + entry.name).sort(), coverage,
    "Native packaged smoke scope differs");
  return report.artifact_sha256;
}

async function selectLatestLaneFolders(root, kind, lanes, runId, maxAttempt) {
  const allowedLanes = new Set(lanes);
  const maxAttemptNum = BigInt(maxAttempt);
  const pattern = /^runtime-([a-z0-9-]+)-(evidence|payload)-([1-9][0-9]*)-([1-9][0-9]*)$/;
  const selected = new Map();
  for (const entry of await readdir(root)) {
    const match = pattern.exec(entry);
    assert(match, "Unexpected native input entry");
    const [, lane, entryKind, entryRunId, attempt] = match;
    assert.equal(entryKind, kind, "Unexpected native input kind");
    assert(allowedLanes.has(lane), "Unsupported Runtime lane");
    assert.equal(entryRunId, runId, "Foreign workflow run input");
    const attemptNum = BigInt(attempt);
    assert(attemptNum <= maxAttemptNum, "Future workflow attempt input");
    const previous = selected.get(lane);
    if (!previous || attemptNum > previous.attemptNum) {
      selected.set(lane, {folder: entry, attempt, attemptNum});
    }
  }
  assert.equal(selected.size, lanes.length, "Incomplete native input set");
  return selected;
}

// Inputs must be separate same-run downloads from GitHub Actions for the same source SHA.
// This verifies the resulting evidence and bytes, not the transport or supplier.
async function verifyRuntime({tag, provenance, evidenceRoot, payloadRoot, output}) {
  assert.equal(parseComponentTag(tag).component, "runtime", "Expected a Runtime component tag");
  assert(["workflow_dispatch", "push"].includes(provenance.event), "Unexpected Runtime payload event");
  for (const key of ["run_id", "run_attempt"]) assert(/^[1-9][0-9]*$(?![\s\S])/.test(provenance[key] ?? ""));
  const lanes = Object.keys(profiles);
  const expected = expectedReleaseAssets(tag).github;
  assert.deepEqual(lanes.flatMap(lane=>namesFor(profiles[lane][0])).sort(), expected,
    "Native profile inventory differs from release plan");
  const evidence = await directory(evidenceRoot), payload = await directory(payloadRoot);
  assert(evidence !== payload && !below(evidence,payload) && !below(payload,evidence), "Native inputs overlap");
  const evidencePicks = await selectLatestLaneFolders(evidence, "evidence", lanes, provenance.run_id, provenance.run_attempt);
  const payloadPicks = await selectLatestLaneFolders(payload, "payload", lanes, provenance.run_id, provenance.run_attempt);
  const batches = [], claims = {}, nativeReceipts = {}, laneAttempts = {};
  for (const lane of lanes) {
    const evidencePick = evidencePicks.get(lane);
    const payloadPick = payloadPicks.get(lane);
    assert.equal(evidencePick.attempt, payloadPick.attempt, "Lane evidence and payload attempt mismatch");
    const laneAttempt = evidencePick.attempt;
    const laneProvenance = {...provenance, run_attempt: laneAttempt};
    const receipts = await directory(join(evidence, evidencePick.folder));
    const artifacts = await directory(join(payload, payloadPick.folder));
    const receiptName = "runtime-" + lane + ".json", names = namesFor(profiles[lane][0]);
    await exactNames(receipts, [receiptName]);
    await exactNames(artifacts, names);
    const file = join(receipts, receiptName), st = await lstat(file);
    assert(st.isFile() && st.nlink === 1 && st.size > 0 && st.size <= 64 * 1024, "Invalid native receipt file");
    const handle = await open(file, "r");
    const bytes = Buffer.alloc(st.size);
    try {
      let offset = 0;
      while (offset < bytes.length) {
        const {bytesRead} = await handle.read(bytes, offset, bytes.length - offset);
        if (!bytesRead) throw new Error("NATIVE_RECEIPT_SIZE");
        offset += bytesRead;
      }
      if ((await handle.read(Buffer.alloc(1))).bytesRead) throw new Error("NATIVE_RECEIPT_SIZE");
    } finally {
      await handle.close();
    }
    const report = JSON.parse(new TextDecoder("utf-8", {fatal: true}).decode(bytes));
    nativeReceipts[lane] = createHash("sha256").update(bytes).digest("hex");
    laneAttempts[lane] = laneAttempt;
    Object.assign(claims, smokeEvidence(report, lane, tag, laneProvenance, names));
    batches.push({tag, source: provenance.source, kind: "github", directory: artifacts});
  }
  assert(isAbsolute(output) && resolve(output) === output, "Expected a normalized output path");
  await directory(dirname(output));
  assert([evidence,payload].every(input=>input !== output && !below(input,output) && !below(output,input)),
    "Native output overlaps source data");
  return finalizeComponent({tag, source: provenance.source, batches, output, makeResult(receipt) {
    assert.deepEqual(Object.fromEntries(Object.entries(receipt.assets).map(([name, asset])=>[name, asset.sha256])),
      claims);
    return {schema: 1, scope:"same-run-native-runtime-and-local-byte-parity", provenance, receipt,
      native_receipt_sha256: nativeReceipts, native_lane_attempts: laneAttempts, fanout: localFanoutPlan(receipt)};
  }});
}

export async function assembleRuntimeNative(inputs) {
  try {
    return await verifyRuntime(inputs);
  } catch {
    throw new Error("RUNTIME_NATIVE_RECEIPT_FAILED");
  }
}

async function run() {
  assert.equal(process.argv.length, 6,
    "Usage: assemble-runtime-release-ci.mjs <tag> <same-run-evidence-root> <same-run-payload-root> <fresh-output>");
  const [tag, evidenceRoot, payloadRoot, output] = process.argv.slice(2);
  const env = process.env;
  assert(isAbsolute(env.GITHUB_EVENT_PATH ?? ""), "Missing GitHub event path");
  const provenance = workflowIdentity(env, await readWorkflowEvent(env.GITHUB_EVENT_PATH), tag);
  const root = await directory(env.GITHUB_WORKSPACE ?? "");
  assert.equal(await directory(resolve(dirname(process.argv[1]), "..")), root, "Assembler checkout mismatch");
  const git = (...args)=>execFileSync("git",args,{cwd:root,encoding:"utf8",stdio:"pipe"}).trim();
  assert.equal(git("rev-parse","HEAD"), provenance.source, "Checkout must match Actions event SHA");
  assert.equal(git("status","--porcelain","--untracked-files=no"), "", "Tracked checkout must be clean");
  const temporary = await directory(env.RUNNER_TEMP ?? "");
  assert([await directory(evidenceRoot),await directory(payloadRoot),resolve(output)].every(path=>below(temporary,path)),
    "Inputs and output must remain inside RUNNER_TEMP");
  await assembleRuntimeNative({tag, provenance, evidenceRoot, payloadRoot, output});
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    await run();
  } catch {
    console.error("RUNTIME_NATIVE_RECEIPT_FAILED");
    process.exitCode = 1;
  }
}
