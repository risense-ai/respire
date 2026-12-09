import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {statSync} from "node:fs";
import {resolve} from "node:path";
import {pathToFileURL} from "node:url";
import {expectedReleaseAssets, parseComponentTag} from "./component-release-plan.mjs";

const registry = "https://registry.npmjs.org";

export function npmTagFor({channel, version}) {
  const npmTag = channel === "dev" ? "dev" : "latest";
  assert(!(npmTag === "latest" && version.includes("-dev.")),
    "Refusing to publish a dev CLI version under the latest npm tag");
  return npmTag;
}

export function planNpmPublish(tag, assetDir) {
  const plan = parseComponentTag(tag);
  assert.equal(plan.component, "cli", "Only the CLI component publishes npm packages");
  const npmTag = npmTagFor(plan);
  const {npm} = expectedReleaseAssets(tag);
  const packages = Object.entries(npm).map(([name, filename]) => {
    const tarball = resolve(assetDir, filename);
    assert(statSync(tarball, {throwIfNoEntry: false})?.isFile(), "Missing expected npm tarball: " + filename);
    return {package: name, version: plan.version, tarball, npmTag};
  }).sort((a, b) => (a.package === "rsrs-cli") - (b.package === "rsrs-cli"));
  assert(packages.length === 9 && packages.at(-1).package === "rsrs-cli" &&
    packages.slice(0, 8).every(({package: name}) => name.startsWith("@rsrsai/")),
  "Expected eight platform packages followed by rsrs-cli");
  return {tag, version: plan.version, channel: plan.channel, npmTag, packages};
}

export async function publishCliNpm({tag, assetDir, dryRun = false, fetchImpl = fetch, spawnImpl = spawnSync,
  log = console.log}) {
  const plan = planNpmPublish(tag, assetDir);
  for (const {package: name, version, tarball, npmTag} of plan.packages) {
    const url = registry + "/" + encodeURIComponent(name) + "/" + encodeURIComponent(version);
    let response;
    try {
      response = await fetchImpl(url, {credentials: "omit", redirect: "error"});
    } catch (error) {
      throw new Error("Registry lookup failed for " + name + "@" + version + ": " + error.message);
    }
    if (response.status === 200) {
      log("already published: " + name + "@" + version);
      continue;
    }
    if (response.status !== 404) {
      throw new Error("Registry returned HTTP " + response.status + " for " + name + "@" + version);
    }
    if (dryRun) {
      log("dry-run: would publish " + name + "@" + version + " with tag " + npmTag);
      continue;
    }
    const result = spawnImpl("npm", ["publish", tarball, "--access", "public", "--tag", npmTag,
      "--provenance", "--ignore-scripts", "--registry", registry], {stdio: "inherit", windowsHide: true});
    if (result.error) throw result.error;
    if (result.status !== 0) {
      throw new Error("npm publish failed for " + name + "@" + version + " (exit " + result.status + ")");
    }
    log("published: " + name + "@" + version + " with tag " + npmTag);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [tag, assetDir, flag, ...extra] = process.argv.slice(2);
  assert(tag && assetDir && extra.length === 0 && (flag === undefined || flag === "--dry-run"),
    "Usage: publish-cli-npm.mjs <cli-tag> <asset-dir> [--dry-run]");
  await publishCliNpm({tag, assetDir, dryRun: flag === "--dry-run"});
}
