import assert from "node:assert/strict";
import {copyFile, lstat, mkdir, readdir, writeFile} from "node:fs/promises";
import {join, resolve} from "node:path";

const positiveInt = /^[1-9][0-9]*$/;
const escapeRegExp = value => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i];
    const value = argv[i + 1];
    assert(key?.startsWith("--") && value !== undefined, `Expected flag/value pair at ${key}`);
    args[key.slice(2)] = value;
  }
  return args;
}

async function copyRegularFiles(sourceDir, destDir, seenNames) {
  for (const name of await readdir(sourceDir)) {
    const src = join(sourceDir, name);
    const st = await lstat(src);
    assert(st.isFile() && !st.isSymbolicLink(), `Expected regular file, got ${src}`);
    if (seenNames) {
      assert(!seenNames.has(name), `Duplicate artifact file across targets: ${name}`);
      seenNames.add(name);
    }
    await copyFile(src, join(destDir, name));
  }
}

async function ensureFreshDest(dest) {
  try {
    const entries = await readdir(dest);
    assert.equal(entries.length, 0, `Destination directory must be empty: ${dest}`);
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    await mkdir(dest, {recursive: true});
  }
}

export async function selectRunArtifacts(options) {
  const {
    root,
    prefix,
    suffix = "",
    targets,
    runId,
    maxAttempt,
    dest,
    layout = "flat",
    writeAttemptFile,
  } = options;
  assert(typeof root === "string" && root.length > 0, "root is required");
  assert(typeof prefix === "string" && prefix.length > 0, "prefix is required");
  assert(typeof dest === "string" && dest.length > 0, "dest is required");
  assert(positiveInt.test(String(runId ?? "")), "Invalid run-id");
  assert(positiveInt.test(String(maxAttempt ?? "")), "Invalid max-attempt");
  assert(["flat", "per-target"].includes(layout), `Unsupported layout: ${layout}`);

  const rootDir = resolve(root);
  const destDir = resolve(dest);
  const maxAttemptNum = BigInt(maxAttempt);
  const entries = await readdir(rootDir);

  if (targets && targets.length > 0) {
    const allowedTargets = new Set(targets);
    assert.equal(allowedTargets.size, targets.length, "Duplicate target in --targets");
    const pattern = new RegExp(`^${escapeRegExp(prefix)}(.+?)${escapeRegExp(suffix)}-([1-9][0-9]*)-([1-9][0-9]*)$`);
    const selected = new Map();
    for (const entry of entries) {
      const fullPath = join(rootDir, entry);
      const st = await lstat(fullPath);
      assert(st.isDirectory() && !st.isSymbolicLink(), `Expected artifact directory: ${entry}`);
      const match = pattern.exec(entry);
      assert(match, `Unexpected artifact entry: ${entry}`);
      const [, target, entryRunId, attempt] = match;
      assert(allowedTargets.has(target), `Unsupported artifact target: ${target}`);
      assert.equal(entryRunId, String(runId), `Foreign run_id in artifact: ${entry}`);
      const attemptNum = BigInt(attempt);
      assert(attemptNum <= maxAttemptNum, `Future attempt in artifact: ${entry}`);
      const previous = selected.get(target);
      if (!previous || attemptNum > previous.attemptNum) {
        selected.set(target, {dir: fullPath, attempt, attemptNum});
      }
    }
    assert.equal(selected.size, allowedTargets.size, `Incomplete artifact set: expected ${allowedTargets.size}, got ${selected.size}`);
    await ensureFreshDest(destDir);
    const seenNames = layout === "flat" ? new Set() : null;
    for (const target of targets) {
      const pick = selected.get(target);
      const outDir = layout === "per-target" ? join(destDir, target) : destDir;
      if (layout === "per-target") await mkdir(outDir, {recursive: true});
      await copyRegularFiles(pick.dir, outDir, seenNames);
    }
    return Object.fromEntries(targets.map(target => [target, selected.get(target).attempt]));
  }

  const pattern = new RegExp(`^${escapeRegExp(prefix)}-([1-9][0-9]*)-([1-9][0-9]*)$`);
  let best = null;
  for (const entry of entries) {
    const fullPath = join(rootDir, entry);
    const st = await lstat(fullPath);
    assert(st.isDirectory() && !st.isSymbolicLink(), `Expected artifact directory: ${entry}`);
    const match = pattern.exec(entry);
    assert(match, `Unexpected artifact entry: ${entry}`);
    const [, entryRunId, attempt] = match;
    assert.equal(entryRunId, String(runId), `Foreign run_id in artifact: ${entry}`);
    const attemptNum = BigInt(attempt);
    assert(attemptNum <= maxAttemptNum, `Future attempt in artifact: ${entry}`);
    if (!best || attemptNum > best.attemptNum) {
      best = {dir: fullPath, attempt, attemptNum};
    }
  }
  assert(best, `No matching artifact found under ${rootDir}`);
  await ensureFreshDest(destDir);
  await copyRegularFiles(best.dir, destDir, null);
  if (writeAttemptFile) {
    await writeFile(resolve(writeAttemptFile), `${best.attempt}\n`, "utf8");
  }
  return best.attempt;
}

if (import.meta.url === `file://${process.argv[1]}` || process.argv[1]?.endsWith("select-run-artifacts.mjs")) {
  const args = parseArgs(process.argv.slice(2));
  const targets = args.targets ? args.targets.split(",").map(s => s.trim()).filter(Boolean) : undefined;
  const result = await selectRunArtifacts({
    root: args.root,
    prefix: args.prefix,
    suffix: args.suffix ?? "",
    targets,
    runId: args["run-id"],
    maxAttempt: args["max-attempt"],
    dest: args.dest,
    layout: args.layout ?? "flat",
    writeAttemptFile: args["write-attempt-file"],
  });
  console.log(JSON.stringify(result));
}
