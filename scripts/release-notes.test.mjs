import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdtempSync, realpathSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";
import {test} from "node:test";
import {isLatest, releaseNotes} from "./release-notes.mjs";

const script = fileURLToPath(new URL("./release-notes.mjs", import.meta.url));

test("latest is component-scoped, numeric, stable-only, and includes equality", () => {
  assert.equal(isLatest("runtime-v2.10.0", ["runtime-v2.9.9", "cli-v99.0.0", "runtime-v3.0.0-dev.1"]), true);
  assert.equal(isLatest("runtime-v2.10.0", [{tag_name: "runtime-v2.10.0"}]), true);
  assert.equal(isLatest("runtime-v2.9.9", ["runtime-v2.10.0"]), false);
  assert.equal(isLatest("cli-v1.0.0", ["cli-v2.0.0"]), false);
  assert.equal(isLatest("client2-v1.0.1", ["client2-v1.0.2"]), false);
  assert.equal(isLatest("cli-v99.0.0-dev.1", []), false);
  assert.equal(isLatest("client2-v1.0.0", []), true);
  assert.throws(() => isLatest("v1.0.0", []), /exact component tag/);
  assert.throws(() => isLatest("cli-v1.0.0", {}), /JSON array/);
  assert.throws(() => isLatest("cli-v1.0.0", [{}]), /tag_name/);
});

test("is-latest accepts JSON arguments and stdin and rejects malformed JSON", () => {
  const run = (args, input) => execFileSync(process.execPath, [script, "is-latest", ...args], {input, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"]}).trim();
  assert.equal(run(["cli-v1.0.0", '["cli-v1.0.1"]']), "false");
  assert.equal(run(["cli-v1.0.0"], "[]"), "true");
  assert.equal(run(["cli-v1.0.0", "-"], "[]"), "true");
  assert.throws(() => run(["cli-v1.0.0", "invalid"]));
});

function repository(t) {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "release-notes-"));
  t.after(() => rmSync(root, {recursive: true, force: true}));
  const cwd = join(root, "source");
  execFileSync("git", ["init", "--quiet", cwd]);
  const git = (...args) => execFileSync("git", args, {cwd, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"]}).trim();
  git("config", "user.name", "Release Notes Test");
  git("config", "user.email", "release-notes@example.invalid");
  const commit = message => {
    writeFileSync(join(cwd, "fixture.txt"), message);
    git("add", "fixture.txt");
    git("-c", "commit.gpgsign=false", "commit", "--quiet", "-m", message);
    return git("rev-parse", "HEAD");
  };
  return {root, cwd, git, commit};
}

test("notes use the previous component tag and stop at the requested SHA", t => {
  const {cwd, git, commit} = repository(t);
  commit("Old release");
  git("tag", "runtime-v1.0.0");
  commit("Shared change");
  git("tag", "cli-v9.0.0");
  const sha = commit("Runtime fix");
  git("tag", "runtime-v1.1.0");
  commit("Future change");
  const notes = releaseNotes("runtime-v1.1.0", sha, cwd);
  assert.match(notes, /Changes since runtime-v1\.0\.0/);
  assert.match(notes, /Shared change/);
  assert.match(notes, /Runtime fix/);
  assert.doesNotMatch(notes, /Old release|Future change/);
  assert.equal(execFileSync(process.execPath, [script, "notes", "runtime-v1.1.0", sha], {cwd, encoding: "utf8"}), notes);
});

test("notes explicitly report no previous tag and shallow history", t => {
  const {root, cwd, git, commit} = repository(t);
  const first = commit("First release");
  assert.match(releaseNotes("cli-v1.0.0", first, cwd), /No previous component tag.*\n\n- First release/);
  git("tag", "cli-v1.0.0");
  const sha = commit("Shallow release");
  const clone = join(root, "shallow");
  execFileSync("git", ["clone", "--quiet", "--depth=1", pathToFileURL(cwd).href, clone]);
  const notes = releaseNotes("cli-v1.1.0", sha, clone);
  assert.match(notes, /No previous component tag/);
  assert.match(notes, /History is shallow/);
  assert.match(notes, /Shallow release/);
  assert.doesNotMatch(notes, /First release/);
  assert.throws(() => releaseNotes("cli-v1.0.0", "HEAD", cwd), /full source commit SHA/);
});

test("notes include a previous component tag on the same commit", t => {
  const {cwd, git, commit} = repository(t);
  const sha = commit("Release candidate");
  git("tag", "runtime-v1.1.0-dev.1");
  git("tag", "runtime-v1.1.0");
  const notes = releaseNotes("runtime-v1.1.0", sha, cwd);
  assert.match(notes, /Changes since runtime-v1\.1\.0-dev\.1/);
  assert.match(notes, /No commits in this release range/);
  assert.doesNotMatch(notes, /No previous component tag/);
});
