import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
  browser = await chromium.launch({ executablePath, headless: true });
});
after(() => browser?.close());

const ok = (details = [], summary = {}) => ({ envelope: { status: "ok", summary, details } });

test("Client2 V1 flows: account JSON files, index rebuild, diary search, and space switch", { timeout: 60000 }, async (t) => {
  let activeSpace = "main";
  const calls = [];

  const scenario = {
    state: {},
    status: { unlocked: true },
    operations: [],
    fileDialog: ({ kind }) => `C:/fixture/${kind}-target.json`,
    commands: {
      account_list: () => ok([{ name: "Main Profile", dir: "C:/fixture/main", current: true }]),
      space_list: () => ok([
        { id: "main", name: "Main Space", current: activeSpace === "main", is_main: true },
        { id: "work", name: "Work Space", current: activeSpace === "work" },
      ]),
      space_use: ({ name }) => {
        assert.equal(name, "v1:work");
        activeSpace = "work";
        calls.push(["space_use", name]);
        return ok([], { space_id: activeSpace });
      },
      capabilities: () => ok(),
      status: () => ok([], { local_alive: 2, workspace: "normal", unlocked: true }),
      memory_revision: () => ok([], { revision: `rev-${activeSpace}` }),
      memory_list: () => ok([{
        id: activeSpace === "work" ? "work-mem-1" : "main-mem-1",
        title: activeSpace === "work" ? "Work Space Memory" : "Main Space Memory",
        content: "Body",
        kind: "context",
        importance: "important",
        tags: [],
        updated_at: "2026-12-01T00:00:00Z",
      }]),
      memory_export: ({ path }) => {
        calls.push(["memory_export", path]);
        return ok({ path, count: 2 });
      },
      memory_import: ({ path }) => {
        calls.push(["memory_import", path]);
        return ok({ imported: 2 });
      },
      index_rebuild: () => {
        calls.push(["index_rebuild"]);
        return ok({}, { rebuilt: true });
      },
      diary_list: () => ok([]),
      diary_search: ({ query }) => {
        calls.push(["diary_search", query]);
        return ok({
          fragments: [{
            source_id: "src-1",
            fragment_id: "frag-1",
            source_version: "v1",
            title: "Diary Hit Title",
            snippet: "Matched diary snippet",
          }],
        });
      },
      diary_fragment: ({ source_id, fragment_id }) => {
        calls.push(["diary_fragment", source_id, fragment_id]);
        return ok({ source_id, fragment_id, text: "Full diary fragment body" });
      },
    },
  };

  const fixture = await startModelsFixture({ scenario });
  const errors = [];
  let context;
  t.after(async () => {
    try { await context?.close(); } finally { await fixture.close(); }
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });

  context = await browser.newContext({ viewport: { width: 1280, height: 860 }, reducedMotion: "reduce" });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  page.on("pageerror", (err) => errors.push(err.stack || err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });

  // Portable JSON transfers now live with the active account and space.
  await page.goto(fixture.url + "#accounts");
  await page.locator('[data-account="export"]').click();
  await page.waitForFunction(() => !document.querySelector('[data-account="export"]')?.disabled);
  await page.locator('[data-account="import"]').click();
  let dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => !document.querySelector('[data-account="import"]')?.disabled);

  // Models: index_rebuild
  await page.goto(`${fixture.url}#models`);
  await page.locator('[data-model="rebuild"]').waitFor();
  await page.locator('[data-model="rebuild"]').click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });

  // Diary: diary_search -> diary_fragment
  await page.goto(`${fixture.url}#diary`);
  await page.locator("[data-search]").waitFor();
  await page.locator("[data-search]").evaluate((el) => el.click());
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('input[name="query"]').fill("architecture");
  await dialog.locator('button[type="submit"]').click();
  await dialog.locator("[data-fragment]").waitFor();
  await dialog.locator("[data-fragment]").click();
  await page.waitForFunction(() => document.body.textContent.includes("Full diary fragment body"));
  while (await page.locator("dialog[open]").count()) {
    await page.keyboard.press("Escape");
  }

  // Accounts: space switch invalidation / fresh reload through Memories.
  await page.goto(`${fixture.url}#memories`);
  await page.locator('[data-select="main-mem-1"]').waitFor();
  assert.equal(await page.locator('[data-select="work-mem-1"]').count(), 0);
  await page.goto(`${fixture.url}#accounts`);
  await page.locator('[data-space-use="v1:work"]').waitFor();
  await page.locator('[data-space-use="v1:work"]').click();
  await page.locator('[data-space-use="v1:work"]').waitFor({ state: "detached" });
  await page.goto(`${fixture.url}#memories`);
  await page.locator('[data-select="work-mem-1"]').waitFor();
  assert.equal(await page.locator('[data-select="main-mem-1"]').count(), 0);
  assert.equal(activeSpace, "work");

  for (const expected of [
    "memory_export",
    "memory_import",
    "index_rebuild",
    "diary_search",
    "diary_fragment",
    "space_use",
  ]) {
    assert.ok(calls.some((c) => c[0] === expected), `Expected ${expected} to be invoked, got ${JSON.stringify(calls)}`);
  }
});
