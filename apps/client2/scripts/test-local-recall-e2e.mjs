import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

test("retired recall verification panel stays absent while vector repair remains available in both languages", { timeout: 60000 }, async t => {
  const fixture = await startModelsFixture({ scenario: { commands: {} } });
  t.after(() => fixture.close());
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch({ executablePath: findChromium(chromium), headless: true });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1440, height: 1100 } });
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(`${fixture.url}#models`);
  const rebuild = page.locator('[data-model="rebuild"]');
  await rebuild.waitFor();
  assert.equal(await page.locator('input[name="query"], [name=benchmark], [data-check-result], [data-stop]').count(), 0);
  assert.equal(await page.locator("[data-recall], [data-fusion], [data-fusion-form], [data-api], select[name=mode]").count(), 0);

  const shots = resolve(process.env.RESPIRE_RECALL_SCREENSHOT_DIR || ".tmp/issue333/screenshots");
  mkdirSync(shots, { recursive: true });
  await rebuild.scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(shots, "local-recall-en.png"), fullPage: true });
  await page.locator("#language-dropdown button").click();
  const reloaded = page.waitForEvent("load");
  await page.locator('#language-dropdown [data-value="zh"]').click();
  await reloaded;
  await page.waitForFunction(() => document.documentElement.lang === "zh-CN");
  await rebuild.waitFor();
  assert.equal(await page.locator('input[name="query"], [name=benchmark], [data-check-result], [data-stop]').count(), 0);
  await rebuild.scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(shots, "local-recall-zh.png"), fullPage: true });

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
