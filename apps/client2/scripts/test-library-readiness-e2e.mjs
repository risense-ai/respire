import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { before, after, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { loadPlaywright, findChromium } from "./test-models-e2e.mjs";
import { libraryCopy } from "../internal/desktop/frontend/ui/i18n/library.js";

const screenshots = resolve(process.env.RESPIRE_LIBRARY_SCREENSHOT_DIR || "output/issue402/screenshots");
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
  test("Local first run and migration review (" + language + ")", async t => {
    const copy = libraryCopy[language];
    const reads = [];
    const status = { data_dir: "E:/fixture/Local & Private", local_alive: 0, local_total: 0, indexed_count: 0, unlocked: true,
      readiness: { local: "ready", migration: "none", sync: "unbound" } };
    const scenario = { status, commands: {
      capabilities: () => ({ envelope: { status: "ok", summary: { capabilities: {} } } }),
      memory_list: () => {
        reads.push(status.data_dir);
        return { envelope: { status: "ok", details: [] } };
      },
    } };
    const fixture = await startModelsFixture({ scenario });
    t.after(() => fixture.close());
    fixture.health.capabilities.push("readiness.v1");
    Object.assign(fixture.preferences, { language, onboardingCompleted: false });
    const context = await browser.newContext({ viewport: { width: 1280, height: 850 }, reducedMotion: "reduce" });
    t.after(() => context.close());
    const errors = [];
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    page.on("pageerror", error => errors.push(error.message));
    await context.route("**/*", route => route.request().url().startsWith(fixture.url) ? route.continue() : route.abort());
    const notice = page.locator("[data-library-notice]");
    const button = name => notice.getByRole("button", { name, exact: true });
    const screenshot = async name => {
      await page.evaluate(() => document.fonts.ready);
      await notice.screenshot({ path: join(screenshots, language + "-" + name + ".png") });
    };
    await page.goto(fixture.url);
    await button(copy.open).waitFor();
    assert.ok((await notice.innerText()).includes(copy.privacy));
    assert.equal(await page.locator("#onboarding").isVisible(), false);
    await screenshot("first-run");
    const listed = page.waitForResponse(response => response.url().endsWith("/api/execute") && reads.length > 0);
    await button(copy.open).click();
    await page.waitForURL(fixture.url + "#memories");
    await listed;
    assert.ok(fixture.preferences.onboardingCompleted);
    assert.ok(reads.length);

    await page.goto(fixture.url + "#overview");
    await notice.waitFor({ state: "attached" });
    assert.equal(await button(copy.open).count(), 0);
    status.unlocked = false;
    status.readiness = { local: "locked", migration: "required", sync: "unavailable" };
    await page.reload();
    await button(copy.later).waitFor();
    for (const text of [copy.conversion, copy.backup, status.data_dir, copy.locked]) {
      assert.ok((await notice.innerText()).includes(text), text);
    }
    await screenshot("migration");
    const beforeDefer = fixture.requests.length;
    await button(copy.later).click();
    await button(copy.resume).waitFor();
    await screenshot("deferred");
    await button(copy.resume).click();
    await button(copy.later).waitFor();
    assert.deepEqual(fixture.requests.slice(beforeDefer).filter(r => r.method === "POST" && r.path !== "/api/telemetry-event"), []);

    // A rejected key is indistinguishable from any other locked response on readiness.v1.
    const retry = async () => {
      const refreshed = page.waitForResponse(r => r.url().endsWith("/api/runtime-status"));
      await button(copy.retry).click();
      await refreshed;
    };
    await retry();
    await notice.getByText(copy.stillLocked).waitFor();
    await screenshot("locked-retry");
    status.readiness.local = "ready";
    status.unlocked = true;
    await retry();
    await notice.locator("[data-library-locked]").waitFor({ state: "hidden" });
    await button(copy.later).waitFor();
    await screenshot("resume");
    status.readiness = { local: "ready", migration: "none", sync: "locked" };
    await retry();
    await notice.locator("section").waitFor({ state: "hidden" });
    for (const state of [null, { local: "uninitialized", migration: "unknown", sync: "unavailable" }]) {
      status.readiness = state;
      status.unlocked = false;
      await page.reload();
      await notice.getByText(copy.unknown).waitFor();
      assert.equal(await button(copy.open).count(), 0);
    }
    fixture.setHealth({ capabilities: ["openapi.v1"] });
    delete status.readiness;
    fixture.preferences.onboardingCompleted = false;
    await page.reload();
    await page.locator("#onboarding").waitFor();
    assert.equal(await notice.locator("section").count(), 0);
    const commands = fixture.requests.filter(r => r.path === "/api/execute").map(r => r.body.name);
    for (const command of commands) {
      assert.ok(["diary_list", "capabilities", "memory_list", "model_engine", "query_log"].includes(command), command);
    }
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
}
