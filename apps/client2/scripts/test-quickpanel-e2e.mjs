import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test } from "node:test";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";
import { startModelsFixture } from "./models-e2e-fixture.mjs";

test("six tray cards fit 360px in both languages, including scaled time values and actions", async t => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "A Chromium browser is required");
  const browser = await chromium.launch({ executablePath, headless: true });
  t.after(() => browser.close());
  const shots = resolve(process.env.RESPIRE_QUICKPANEL_SCREENSHOT_DIR || "artifacts/issue339/screenshots");
  mkdirSync(shots, { recursive: true });
  for (const language of ["en", "zh"]) {
    for (const scale of [1, 1.25]) {
      await t.test(`${language} at ${scale}x`, async t => {
        const status = { local_alive: 1234, sync_live: { remote_alive: 4567, pending: 12 },
          inference: { last_inference_unix: null }, retrieval_index: { state: "ready" } };
        const fixture = await startModelsFixture({ scenario: { status, commands: { sync: () => ({}) } } });
        fixture.preferences.language = language;
        const context = await browser.newContext({ viewport: { width: 360, height: 640 } });
        const errors = [];
        t.after(async () => {
          await context.close();
          await fixture.close();
          assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
        });
        const page = await context.newPage();
        page.on("pageerror", error => errors.push(error.message));
        await page.addInitScript(scale => {
          localStorage.setItem("respire-appearance", JSON.stringify({ uiScale: scale }));
        }, scale);
        await page.goto(`${fixture.url}quickpanel.html`);
        await page.evaluate(scale => {
          document.documentElement.style.zoom = String(scale);
          window.dispatchEvent(new Event("resize"));
        }, scale);
        assert.equal(await page.evaluate(() => Number(getComputedStyle(document.documentElement).zoom)), scale);
        await page.waitForFunction(() => document.querySelectorAll(".qp-metrics .metric").length === 6);
        const labels = await page.locator(".qp-metrics .metric > span").allTextContents();
        if (language === "en") assert.deepEqual(labels, [
          "Local Memories", "Cloud Memories", "Pending Sync", "Index Status", "Last Inference Time", "Last Sync Time",
        ]);
        assert.equal(await page.locator(".panel, .facts").count(), 0);
        const never = language === "en" ? "Never" : "\u4ece\u672a";
        const values = page.locator(".qp-metrics .metric strong");
        assert.equal(await values.nth(4).textContent(), never);
        assert.equal(await values.nth(5).textContent(), never);
        assert.equal(await page.locator("#qp-open").textContent(), language === "en" ? "Open Respire" : "\u6253\u5f00 Respire");

        for (const source of ["last_success_at", "last_sync_at", "scheduler"]) {
          status.inference.last_inference_unix = 1798012800;
          status.sync_live.last_success_at = source === "last_success_at" ? "2026-12-23T23:59:00Z" : null;
          status.sync_live.last_sync_at = source === "last_sync_at" ? "2026-12-24T23:59:00Z" : null;
          status.sync_scheduler = { last_success_unix: source === "scheduler" ? 1798156740 : null };
          await page.locator("#qp-refresh").click();
          await page.waitForFunction(never => [...document.querySelectorAll(".qp-time strong")].every(n => n.textContent !== never), never);
        }
        await page.waitForFunction(() => document.fonts.status === "loaded");
        await page.waitForTimeout(100);
        assert.ok(fixture.panelSizes.length);
        await page.setViewportSize({ width: 360, height: fixture.panelSizes.at(-1) });
        await page.waitForTimeout(100);
        const layout = await page.evaluate(() => {
          const root = document.documentElement;
          const body = document.querySelector(".qp-body");
          const cards = [...document.querySelectorAll(".qp-metrics .metric")];
          const textClipped = [...document.querySelectorAll(".qp-metrics span, .qp-metrics strong, button")].some(node =>
            node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1);
          return { documentFits: root.scrollWidth <= innerWidth && root.scrollHeight <= innerHeight,
            bodyFits: body.scrollWidth <= body.clientWidth && body.scrollHeight <= body.clientHeight, textClipped,
            columns: new Set(cards.map(n => Math.round(n.getBoundingClientRect().left))).size,
            rows: new Set(cards.map(n => Math.round(n.getBoundingClientRect().top))).size };
        });
        assert.deepEqual(layout, { documentFits: true, bodyFits: true, textClipped: false, columns: 2, rows: 3 },
          JSON.stringify(await page.evaluate(() => ({ w:innerWidth,h:innerHeight,
            sw:document.documentElement.scrollWidth,sh:document.documentElement.scrollHeight,
            body:document.body.getBoundingClientRect().toJSON(), zoom:getComputedStyle(document.documentElement).zoom }))));
        await page.screenshot({ path: resolve(shots, `quickpanel-${language}-${scale}.png`) });
        await page.locator("#qp-open").click();
        assert.ok(fixture.requests.some(r => r.path === "/api/open-main"));
        await page.locator("#qp-sync").click();
        await page.waitForFunction(() => !document.querySelector("#qp-sync").disabled);
        assert.ok(fixture.requests.some(r => r.body?.name === "sync"));
        status.inference.last_inference_unix = 0;
        status.sync_live.last_success_at = "";
        status.sync_live.last_sync_at = "";
        status.sync_scheduler.last_success_unix = 0;
        await page.locator("#qp-refresh").click();
        await page.waitForFunction(never => [...document.querySelectorAll(".qp-time strong")].every(n => n.textContent === never), never);
      });
    }
  }
});
