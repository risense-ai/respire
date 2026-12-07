import assert from "node:assert/strict";
import {mkdtemp, realpath, rm, writeFile} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {test} from "node:test";
import {expectedReleaseAssets} from "./component-release-plan.mjs";
import {npmTagFor, planNpmPublish, publishCliNpm} from "./publish-cli-npm.mjs";

const registry = "https://registry.npmjs.org";
const silent = () => {};

async function makeAssets(t, tag) {
  const directory = await mkdtemp(join(await realpath(tmpdir()), "publish-cli-npm-"));
  t.after(() => rm(directory, {recursive: true, force: true}));
  for (const filename of Object.values(expectedReleaseAssets(tag).npm)) {
    await writeFile(join(directory, filename), "fixture:" + filename);
  }
  return directory;
}

const status = code => ({status: code});

test("maps channels to npm tags and orders platform packages before rsrs-cli", async t => {
  const tag = "cli-v2.0.0";
  const directory = await makeAssets(t, tag);
  const plan = planNpmPublish(tag, directory);
  assert.equal(plan.version, "2.0.0");
  assert.equal(plan.npmTag, "latest");
  assert.equal(plan.packages.length, 9);
  assert.deepEqual(plan.packages.slice(0, 8).map(({package: name}) => name), [
    "@rsrsai/linux-x64-gnu", "@rsrsai/linux-x64", "@rsrsai/linux-arm64-gnu", "@rsrsai/linux-arm64",
    "@rsrsai/macos-x64", "@rsrsai/macos-arm64", "@rsrsai/win-x64", "@rsrsai/win-arm64",
  ]);
  assert.equal(plan.packages.at(-1).package, "rsrs-cli");
  assert.equal(plan.packages.at(-1).tarball, join(directory, "rsrs-cli-2.0.0.tgz"));
  const dev = planNpmPublish("cli-v2.0.0-dev.4", await makeAssets(t, "cli-v2.0.0-dev.4"));
  assert.equal(dev.npmTag, "dev");
  assert.throws(() => planNpmPublish("runtime-v2.0.0", directory), /Only the CLI/);
});

test("skips packages that the registry already reports with HTTP 200", async t => {
  const directory = await makeAssets(t, "cli-v2.0.0");
  const urls = [];
  await publishCliNpm({
    tag: "cli-v2.0.0", assetDir: directory, log: silent,
    fetchImpl: async url => { urls.push(url); return status(200); },
    spawnImpl: () => assert.fail("npm publish must not run for an existing version"),
  });
  assert.equal(urls.length, 9);
  assert.equal(urls[0], registry + "/%40rsrsai%2Flinux-x64-gnu/2.0.0");
  assert.equal(urls.at(-1), registry + "/rsrs-cli/2.0.0");
});

test("publishes HTTP 404 packages in order with the required npm flags", async t => {
  const directory = await makeAssets(t, "cli-v2.0.0");
  const calls = [];
  await publishCliNpm({
    tag: "cli-v2.0.0", assetDir: directory, log: silent,
    fetchImpl: async () => status(404),
    spawnImpl: (command, args, options) => { calls.push({command, args, options}); return status(0); },
  });
  assert.equal(calls.length, 9);
  assert.equal(calls[0].command, "npm");
  assert.deepEqual(calls[0].args, ["publish", join(directory, "rsrsai-linux-x64-gnu-2.0.0.tgz"),
    "--access", "public", "--tag", "latest", "--provenance", "--ignore-scripts", "--registry", registry]);
  assert.equal(calls.at(-1).args[1], join(directory, "rsrs-cli-2.0.0.tgz"));
  assert.deepEqual(calls.at(-1).options, {stdio: "inherit", windowsHide: true});
});

test("fails closed on unexpected registry status and network errors", async t => {
  const directory = await makeAssets(t, "cli-v2.0.0");
  const spawnImpl = () => assert.fail("npm publish must not run after a failed lookup");
  await assert.rejects(publishCliNpm({
    tag: "cli-v2.0.0", assetDir: directory, log: silent, spawnImpl,
    fetchImpl: async () => status(500),
  }), /Registry returned HTTP 500/);
  await assert.rejects(publishCliNpm({
    tag: "cli-v2.0.0", assetDir: directory, log: silent, spawnImpl,
    fetchImpl: async () => { throw new Error("offline"); },
  }), /Registry lookup failed for @rsrsai\/linux-x64-gnu@2.0.0: offline/);
});

test("refuses to publish a dev CLI tag under latest", async t => {
  const tag = "cli-v2.0.0-dev.7";
  const directory = await makeAssets(t, tag);
  assert.equal(npmTagFor({channel: "dev", version: "2.0.0-dev.7"}), "dev");
  assert.throws(() => npmTagFor({channel: "stable", version: "2.0.0-dev.7"}),
    /Refusing to publish a dev CLI version under the latest npm tag/);
  const calls = [];
  await publishCliNpm({
    tag, assetDir: directory, log: silent,
    fetchImpl: async () => status(404),
    spawnImpl: (command, args) => { calls.push(args); return status(0); },
  });
  assert.equal(calls.length, 9);
  for (const args of calls) {
    assert.equal(args[5], "dev");
    assert.ok(!args.includes("latest"));
  }
});

test("dry run checks the registry without invoking npm publish", async t => {
  const directory = await makeAssets(t, "cli-v2.0.0");
  const messages = [];
  await publishCliNpm({
    tag: "cli-v2.0.0", assetDir: directory, dryRun: true,
    fetchImpl: async () => status(404),
    spawnImpl: () => assert.fail("npm publish must not run during a dry run"),
    log: message => messages.push(message),
  });
  assert.equal(messages.length, 9);
  assert.match(messages[0], /^dry-run: would publish /);
});
