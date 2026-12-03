import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {readFileSync} from "node:fs";
import {pathToFileURL} from "node:url";
import {parseComponentTag} from "./component-release-plan.mjs";

export function isLatest(tag, publishedTags) {
  const current = parseComponentTag(tag);
  assert(Array.isArray(publishedTags), "Published tags must be a JSON array");
  if (current.channel === "dev") return false;
  const version = current.version.split(".").map(Number);
  return publishedTags.every(entry => {
    const name = typeof entry === "string" ? entry : entry?.tag_name;
    assert.equal(typeof name, "string", "Published tags must contain strings or release tag_name fields");
    if (!new RegExp(`^${current.component}-v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$`).test(name)) return true;
    const other = parseComponentTag(name).version.split(".").map(Number);
    for (let i = 0; i < version.length; i++) {
      if (version[i] !== other[i]) return version[i] > other[i];
    }
    return true;
  });
}

export function releaseNotes(tag, sha, cwd = process.cwd()) {
  const {component} = parseComponentTag(tag);
  assert(/^[a-fA-F0-9]{40}$/.test(sha), "Expected a full source commit SHA");
  const git = (...args) => execFileSync("git", args, {cwd, encoding: "utf8"}).trim();
  git("rev-parse", "--verify", `${sha}^{commit}`);
  const shallow = git("rev-parse", "--is-shallow-repository") === "true";
  const tags = git("tag", "--merged", sha, "--list", `${component}-v*`).split("\n")
    .filter(name => new RegExp(`^${component}-v\\d+\\.\\d+\\.\\d+(?:-dev\\.\\d+)?$`).test(name) && name !== tag);
  const previous = tags.length
    ? git("describe", "--tags", "--abbrev=0", ...tags.flatMap(name => ["--match", name]), sha)
    : undefined;
  const commits = git("log", "--format=- %s (%h)", previous ? `${previous}..${sha}` : sha);
  const lines = [`# ${tag}`, "", `Built from ${sha}.`, ""];
  if (previous) lines.push(`Changes since ${previous}:`, "");
  else lines.push("No previous component tag is available; showing available history.", "");
  if (shallow) lines.push("History is shallow; the commit list may be incomplete.", "");
  lines.push(commits || "No commits in this release range.", "");
  return lines.join("\n");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [command, tag, input, ...extra] = process.argv.slice(2);
  assert(extra.length === 0, "Unexpected release notes arguments");
  if (command === "notes") {
    process.stdout.write(releaseNotes(tag, input));
  } else {
    assert(command === "is-latest" && tag, "Usage: release-notes.mjs notes <tag> <sha> | is-latest <tag> <published-tags-json-or-stdin>");
    const json = input === undefined || input === "-" ? readFileSync(0, "utf8") : input;
    console.log(isLatest(tag, JSON.parse(json)));
  }
}
