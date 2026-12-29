import assert from "node:assert/strict";
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {test} from "node:test";
import {selectRunArtifacts} from "./select-run-artifacts.mjs";

async function writeArtifact(root, name, files) {
  const dir = join(root, name);
  await mkdir(dir, {recursive: true});
  for (const [file, content] of Object.entries(files)) {
    await writeFile(join(dir, file), content);
  }
}

test("multi-target cross-attempt selection picks latest attempt per target (flat)", async t => {
  const base = await mkdtemp(join(tmpdir(), "select-artifacts-flat-"));
  t.after(() => rm(base, {recursive: true, force: true}));
  const raw = join(base, "raw");
  const dest = join(base, "dest");
  await writeArtifact(raw, "cli-linux-x64-native-payload-100-1", {"rsrs-linux-x64": "v1"});
  await writeArtifact(raw, "cli-darwin-arm64-native-payload-100-1", {"rsrs-darwin-arm64": "old"});
  await writeArtifact(raw, "cli-darwin-arm64-native-payload-100-2", {"rsrs-darwin-arm64": "new"});

  const picked = await selectRunArtifacts({
    root: raw, prefix: "cli-", suffix: "-native-payload",
    targets: ["linux-x64", "darwin-arm64"], runId: "100", maxAttempt: "2",
    dest, layout: "flat",
  });
  assert.deepEqual(picked, {"linux-x64": "1", "darwin-arm64": "2"});
  assert.equal(await readFile(join(dest, "rsrs-linux-x64"), "utf8"), "v1");
  assert.equal(await readFile(join(dest, "rsrs-darwin-arm64"), "utf8"), "new");
});

test("multi-target selection supports per-target layout", async t => {
  const base = await mkdtemp(join(tmpdir(), "select-artifacts-per-"));
  t.after(() => rm(base, {recursive: true, force: true}));
  const raw = join(base, "raw");
  const dest = join(base, "dest");
  await writeArtifact(raw, "client2-windows-amd64-native-payload-55-1", {"SHA256SUMS": "win"});
  await writeArtifact(raw, "client2-darwin-arm64-native-payload-55-3", {"SHA256SUMS": "mac"});

  const picked = await selectRunArtifacts({
    root: raw, prefix: "client2-", suffix: "-native-payload",
    targets: ["windows-amd64", "darwin-arm64"], runId: "55", maxAttempt: "3",
    dest, layout: "per-target",
  });
  assert.deepEqual(picked, {"windows-amd64": "1", "darwin-arm64": "3"});
  assert.equal(await readFile(join(dest, "windows-amd64", "SHA256SUMS"), "utf8"), "win");
  assert.equal(await readFile(join(dest, "darwin-arm64", "SHA256SUMS"), "utf8"), "mac");
});

test("single-artifact selection picks latest attempt and writes attempt file", async t => {
  const base = await mkdtemp(join(tmpdir(), "select-artifacts-single-"));
  t.after(() => rm(base, {recursive: true, force: true}));
  const raw = join(base, "raw");
  const dest = join(base, "dest");
  const attemptFile = join(base, "attempt.txt");
  await writeArtifact(raw, "client2-candidate-77-1", {"candidate.json": "{\"a\":1}"});
  await writeArtifact(raw, "client2-candidate-77-2", {"candidate.json": "{\"a\":2}"});

  const attempt = await selectRunArtifacts({
    root: raw, prefix: "client2-candidate", runId: "77", maxAttempt: "3",
    dest, writeAttemptFile: attemptFile,
  });
  assert.equal(attempt, "2");
  assert.equal(await readFile(join(dest, "candidate.json"), "utf8"), "{\"a\":2}");
  assert.equal(await readFile(attemptFile, "utf8"), "2\n");
});

test("fails closed on missing target, foreign run, future attempt, unexpected entry, and duplicate flat file", async t => {
  const base = await mkdtemp(join(tmpdir(), "select-artifacts-fail-"));
  t.after(() => rm(base, {recursive: true, force: true}));

  const missing = join(base, "missing");
  await writeArtifact(missing, "cli-linux-x64-native-payload-10-1", {"a": "1"});
  await assert.rejects(() => selectRunArtifacts({
    root: missing, prefix: "cli-", suffix: "-native-payload",
    targets: ["linux-x64", "darwin-arm64"], runId: "10", maxAttempt: "1",
    dest: join(base, "out-missing"),
  }), /Incomplete artifact set/);

  const foreign = join(base, "foreign");
  await writeArtifact(foreign, "cli-linux-x64-native-payload-99-1", {"a": "1"});
  await assert.rejects(() => selectRunArtifacts({
    root: foreign, prefix: "cli-", suffix: "-native-payload",
    targets: ["linux-x64"], runId: "10", maxAttempt: "1",
    dest: join(base, "out-foreign"),
  }), /Foreign run_id/);

  const future = join(base, "future");
  await writeArtifact(future, "cli-linux-x64-native-payload-10-3", {"a": "1"});
  await assert.rejects(() => selectRunArtifacts({
    root: future, prefix: "cli-", suffix: "-native-payload",
    targets: ["linux-x64"], runId: "10", maxAttempt: "2",
    dest: join(base, "out-future"),
  }), /Future attempt/);

  const unexpected = join(base, "unexpected");
  await writeArtifact(unexpected, "unrelated-folder", {"a": "1"});
  await assert.rejects(() => selectRunArtifacts({
    root: unexpected, prefix: "client2-candidate", runId: "10", maxAttempt: "2",
    dest: join(base, "out-unexpected"),
  }), /Unexpected artifact entry/);

  const dup = join(base, "dup");
  await writeArtifact(dup, "cli-linux-x64-native-payload-10-1", {"same.json": "1"});
  await writeArtifact(dup, "cli-darwin-arm64-native-payload-10-2", {"same.json": "2"});
  await assert.rejects(() => selectRunArtifacts({
    root: dup, prefix: "cli-", suffix: "-native-payload",
    targets: ["linux-x64", "darwin-arm64"], runId: "10", maxAttempt: "2",
    dest: join(base, "out-dup"), layout: "flat",
  }), /Duplicate artifact file/);
});
