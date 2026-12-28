// Draft fixture qualification only. Rerun after the Project #5 prerequisite gate passes.
// node test-cases/modern-ready-compiled.mjs <absolute-preview-runtime> <absolute-359-runtime>
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {readFile, readdir, stat} from "node:fs/promises";
import {join} from "node:path";
import {withRuntime} from "./targets.mjs";
import {loadScenarios, runScenario} from "./runner.mjs";

const binaries = process.argv.slice(2);
assert.equal(binaries.length, 2, "Supply Preview and unchanged #359 Runtime paths");
const scenarios = (await loadScenarios()).filter(scenario => ["E2E-001", "E2E-007"].includes(scenario.id));
assert.equal(scenarios.length, 2);
for (const [index, binary] of binaries.entries()) {
  const initialization = index === 0 ? "plaintext-create" : "legacy-unlock";
  console.log("DRAFT TARGET " + initialization + " sha256=" +
    createHash("sha256").update(await readFile(binary)).digest("hex"));
  let root;
  await withRuntime(binary, {syntheticReady: true, initialization}, async context => {
    root = context.ownedRoot;
    assert.notEqual(context.env.RSRS_RPC_PORT, "15169");
    assert.equal(context.env.HOME, root);
    assert.equal(context.env.USERPROFILE, root);
    assert.equal(context.env.RSRS_DATA_DIR, join(root, "profile"));
    for (const scenario of scenarios) {
      await runScenario(scenario, context.target);
      console.log("OBSERVED " + initialization + " " + scenario.id + " unchanged assertions completed");
    }
    const content = "fixture-owned-" + "full-body-".repeat(80) + "tail-marker";
    const saved = await context.target.request({method: "POST", path: "/v1/memories",
      body: {title: "Synthetic fixture", content, importance: "trivial"}});
    assert.equal(saved.status, 201);
    assert.equal(typeof saved.data.id, "string");
    const shown = await context.target.request({method: "GET", path: "/v1/memories/" + saved.data.id});
    assert.equal(shown.status, 200);
    assert.equal(shown.data.id, saved.data.id);
    assert.equal(shown.data.content, content);
    assert.equal(shown.data.title, "Synthetic fixture");
    assert.equal((await readdir(context.env.RSRS_DATA_DIR)).includes("session.json"), index === 1);
    console.log("OBSERVED " + initialization + " full-body create/show and session boundary");
  });
  await assert.rejects(stat(root), {code: "ENOENT"});
  console.log("OBSERVED " + initialization + " owned process joined and synthetic profile removed");
}
