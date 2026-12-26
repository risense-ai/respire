import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

test("local recall verification, benchmark and vector repair remain available in both languages", { timeout: 60000 }, async t => {
  const recalls = [], probes = [];
  const fixture = await startModelsFixture({ scenario: { commands: {
    memory_search(args) {
      recalls.push(args);
      assert.equal(Object.hasOwn(args, "mode"), false);
      return { envelope: { status: "ok", summary: { count: 1, recall_mode: "fast",
        indexed_candidates: 1, index_pending: 0 }, details: [] } };
    },
    model_probe(args) {
      probes.push(args);
      return { envelope: { status: "ok", summary: { elapsed_ms: 1.5, selected: "cpu" }, details: [] } };
    },
  } } });
  t.after(() => fixture.close());
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch({ executablePath: findChromium(chromium), headless: true });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1440, height: 1100 } });
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(`${fixture.url}#models`);
  const query = page.locator('input[name="query"]');
  await query.waitFor();
  assert.equal(await page.locator("[data-recall], [data-fusion], [data-fusion-form], [data-api], select[name=mode]").count(), 0);
  const form = query.locator("xpath=ancestor::form");
  await query.fill("local verification");
  await form.locator("[type=submit]").click();
  await page.waitForFunction(() => document.querySelector("[data-check-result]")?.textContent.includes("fast"));
  assert.equal(recalls.length, 1);
  assert.deepEqual(recalls[0], { query: "local verification", titles: true, limit: 20 });
  await form.locator("[name=benchmark]").check();
  await form.locator("[type=submit]").click();
  await page.waitForFunction(() => document.querySelectorAll("[data-check-result] tbody tr").length === 9);
  assert.equal(recalls.length, 10);
  assert.equal(probes.length, 9);

  const shots = resolve(process.env.RESPIRE_RECALL_SCREENSHOT_DIR || ".tmp/issue333/screenshots");
  mkdirSync(shots, { recursive: true });
  await query.scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(shots, "local-recall-en.png"), fullPage: true });
  await page.locator("#language-dropdown button").click();
  const reloaded = page.waitForEvent("load");
  await page.locator('#language-dropdown [data-value="zh"]').click();
  await reloaded;
  await page.waitForFunction(() => document.documentElement.lang === "zh-CN");
  await page.locator('[data-model="rebuild"]').waitFor();
  await query.waitFor();
  await query.scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(shots, "local-recall-zh.png"), fullPage: true });

  const rebuild = page.locator('[data-model="rebuild"]');
  assert.equal(await rebuild.count(), 1);
  await rebuild.click();
  await page.locator('dialog[open] button[type="submit"]').click();
  await page.waitForFunction(() => !document.querySelector('[data-model="cancel"]')?.hidden);
  assert.equal(fixture.rebuild?.name, "index_rebuild");
  await page.locator('[data-model="cancel"]').click();
  await page.waitForFunction(() => document.querySelector('[data-model="cancel"]')?.hidden);
  assert.deepEqual(fixture.cancellations, [fixture.rebuild.id]);
  assert.deepEqual(errors, []);
  assert.deepEqual(fixture.errors, []);
});
