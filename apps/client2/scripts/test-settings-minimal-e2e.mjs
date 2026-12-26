import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const screenshots = resolve(process.env.RESPIRE_SETTINGS_SCREENSHOT_DIR || "output/issue337/screenshots");
let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "A Chromium browser is required");
  browser = await chromium.launch({ executablePath, headless: true });
  mkdirSync(screenshots, { recursive: true });
});
after(() => browser?.close());

for (const language of ["en", "zh"]) {
  test(`Issue 337 minimal settings and unified updates (${language})`, { timeout: 45000 }, async t => {
    const fixture = await startModelsFixture({ scenario: {
      state: { updates: { latest: "Client2 3.0.0 / Runtime 3.0.0 / CLI 3.0.0", available: false } },
      status: { data_dir: "C:/synthetic/respire", unlocked: true },
    } });
    Object.assign(fixture.preferences, { language, autoUpdate: true });
    const context = await browser.newContext({ viewport: { width: 1180, height: 900 }, reducedMotion: "reduce" });
    const page = await context.newPage();
    page.setDefaultTimeout(7000);
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await context.route("**/*", route => new URL(route.request().url()).origin === new URL(fixture.url).origin ? route.continue() : route.abort());
    t.after(async () => {
      try { await context.close(); } finally { await fixture.close(); }
      assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
    });
    await page.addInitScript(() => {
      localStorage.setItem("respire-appearance", JSON.stringify({ uiScale: 2, readSize: 30, uiFont: "serif" }));
    });
    await page.goto(`${fixture.url}#settings`);
    await page.locator("[data-data-dir]").waitFor();
    await page.waitForFunction(() => document.querySelector("[data-data-dir]")?.textContent === "C:/synthetic/respire");
    assert.equal(await page.locator("[data-data-dir]").textContent(), "C:/synthetic/respire");
    assert.equal(await page.locator('[data-pref-group="closeBehavior"], [data-pref="autoRuntime"], [name="diary"], [data-language], [name="uiScale"], [name="dir"]').count(), 0);
    assert.equal(await page.locator("#view > .tabs button").count(), 3);
    const appearance = await page.evaluate(() => ({
      zoom: getComputedStyle(document.documentElement).zoom,
      font: document.documentElement.style.getPropertyValue("--user-ui-font"),
      size: document.documentElement.style.getPropertyValue("--read-size"),
    }));
    assert.deepEqual(appearance, { zoom: "1", font: "", size: "" });
    const wheel = await page.evaluate(() => {
      const event = new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, bubbles: true, cancelable: true });
      window.dispatchEvent(event);
      return { canceled: event.defaultPrevented, zoom: getComputedStyle(document.documentElement).zoom, saved: JSON.parse(localStorage.getItem("respire-appearance")) };
    });
    assert.equal(wheel.canceled, false);
    assert.equal(wheel.zoom, "1");
    assert.equal(wheel.saved.uiScale, 2);
    await page.evaluate(() => window.dispatchEvent(new CustomEvent("respire-close-request")));
    assert.equal(await page.locator("dialog.close-confirm-dialog").count(), 0);
    await page.route("**/api/open-data-dir", route => route.fulfill({ json: { ok: true, result: "opened" } }));
    const folderRequest = page.waitForRequest("**/api/open-data-dir");
    await page.locator("[data-open-data-dir]").click();
    assert.deepEqual((await folderRequest).postDataJSON(), {});
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({ path: join(screenshots, `settings-${language}.png`), fullPage: true });

    // The app language change persists its one preference; CLI synchronization
    // is owned by the host and never requires an extra frontend action.
    const nextLanguage = language === "en" ? "zh" : "en";
    await page.locator(`[data-pref-group="language"] [data-pref-opt="${nextLanguage}"]`).click();
    await page.waitForFunction(value => document.documentElement.lang === value, nextLanguage === "zh" ? "zh-CN" : "en");
    assert.equal(fixture.preferences.language, nextLanguage);
    assert.equal(fixture.requests.some(request => request.path === "/api/cli-language"), false);
    await page.locator(`[data-pref-group="language"] [data-pref-opt="${language}"]`).click();
    await page.waitForFunction(value => document.documentElement.lang === value, language === "zh" ? "zh-CN" : "en");
    await page.evaluate(() => { location.hash = "updates"; });
    await page.locator("[data-update]").waitFor();
    assert.equal(await page.locator("#view .panel").count(), 1);
    assert.equal(await page.locator("#view [data-pref]").count(), 1);
    assert.equal(await page.locator("[data-update]").count(), 1);
    assert.equal(await page.locator("#view select").count(), 0);
    const channel = page.locator('[data-pref-group="clientChannel"]');
    assert.equal(await channel.getAttribute("role"), "radiogroup");
    assert.deepEqual(await channel.locator('[role="radio"]').allTextContents(), ["Release", "Dev"]);
    for (const next of ["dev", "stable"]) {
      await channel.locator(`[data-pref-opt="${next}"]`).click();
      await page.waitForFunction(value => document.querySelector(`[data-pref-group="clientChannel"] [data-pref-opt="${value}"]`)?.getAttribute("aria-checked") === "true", next);
      assert.equal(fixture.preferences.clientChannel, next);
      assert.equal(fixture.preferences.runtimeChannel, next);
      assert.equal(await channel.locator('[aria-checked="true"]').count(), 1);
    }
    await page.locator('[data-pref="autoUpdate"]').uncheck();
    await page.waitForFunction(() => !document.querySelector('[data-pref="autoUpdate"]').disabled);
    assert.equal(fixture.preferences.autoUpdate, false);
    await page.locator('[data-pref="autoUpdate"]').check();
    let checks = 0, applies = 0;
    await page.route("**/api/updates/check", route => {
      checks++;
      return route.fulfill({ json: { ok: true, result: { latest: "Client2 3.0.0 / Runtime 3.0.0 / CLI 3.0.0", available: true } } });
    });
    await page.route("**/api/updates/apply", route => {
      applies++;
      return route.fulfill({ json: { ok: true, result: "updating" } });
    });
    // The fixture's state stream must publish the result just as the host does.
    await page.route("**/api/state", async route => {
      const response = await route.fetch();
      const body = await response.json();
      body.result.updates.available = checks > 0;
      return route.fulfill({ json: body });
    });
    await page.locator("[data-update]").click();
    await page.waitForFunction(() => !document.querySelector("[data-update]").disabled);
    assert.equal(checks, 1);
    assert.equal(applies, 0);
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({ path: join(screenshots, `updates-${language}.png`), fullPage: true });
    await page.locator("[data-update]").click();
    await page.waitForFunction(() => !document.querySelector("[data-update]").disabled);
    assert.equal(applies, 1);
    assert.equal(checks, 1);
    assert.equal(fixture.requests.some(request => request.body?.name === "data_dir_set"), false);
    await page.evaluate(() => { location.hash = "injection"; });
    await page.locator('[data-agents]').waitFor();
    assert.equal(await page.locator('[data-dev-toggle="activity"]').count(), 0);
    assert.equal(await page.locator('[data-view-activity]').count(), 0);
  });
}
