import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { loadPlaywright, findChromium } from "./test-models-e2e.mjs";
import { libraryCopy } from "../internal/desktop/frontend/ui/i18n/library.js";

const screenshots = resolve(process.env.RESPIRE_LIBRARY_SCREENSHOT_DIR || "output/issue402/screenshots");
for (const language of ["en", "zh"]) {
  test("Explicit locked library migration (" + language + ")", async t => {
    const copy = libraryCopy[language];
    const target = { instance_id: "fixture", generation: 1, data_dir: "E:/fixture/Legacy & Private" };
    const locked = { local: "locked", migration: "required", sync: "unavailable" };
    const status = { data_dir: target.data_dir, account_id: "account", library_destination: target,
      store_ready: false, unlocked: false, readiness: locked };
    const fixture = await startModelsFixture({ scenario: { status } });
    t.after(() => fixture.close());
    fixture.health.capabilities.push("readiness.v1");
    Object.assign(fixture.preferences, { language, onboardingCompleted: false });
    const { chromium } = loadPlaywright();
    const executablePath = findChromium(chromium);
    assert.ok(executablePath);
    const browser = await chromium.launch({ executablePath, headless: true });
    t.after(() => browser.close());
    const page = await browser.newPage({ viewport: { width: 1280, height: 850 }, reducedMotion: "reduce" });
    page.setDefaultTimeout(6000);
    const errors = [], writes = [];
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    page.on("pageerror", error => errors.push(error.message));
    await page.route("**/*", async route => {
      const request = route.request();
      if (!request.url().startsWith(fixture.url)) return route.abort();
      const path = new URL(request.url()).pathname;
      if (path !== "/api/library-migrate") return route.continue();
      writes.push([request.method(), request.headers()["x-respire-client"], request.postDataJSON()]);
      if (writes.length === 1) {
        await pending;
        return route.fulfill({ status: 409, json: { ok: false, error: "conflict" } });
      }
      if (writes.length === 2) return route.abort();
      Object.assign(status, { store_ready: true, unlocked: true,
        readiness: { local: "ready", migration: "none", sync: "unbound" } });
      delete status.library_destination;
      if (writes.length === 3) return route.abort();
      return route.fulfill({ json: { ok: true, result: { local: "ready" } } });
    });
    const notice = page.locator("[data-library-notice]");
    const button = name => notice.getByRole("button", { name, exact: true });
    mkdirSync(screenshots, { recursive: true });
    const shot = name => notice.screenshot({ path: join(screenshots, language + "-migrate-" + name + ".png") });
    await page.goto(fixture.url);
    await notice.getByText(copy.pending).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    fixture.health.capabilities.push("library.migrate.v1");
    fixture.setHealth({ generation: 2 });
    await page.reload();
    await notice.getByText(copy.pending).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    fixture.setHealth({ generation: 1, lan_enabled: true });
    await page.reload();
    await notice.getByText(copy.pending).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    fixture.setHealth({ lan_enabled: false, account_id: "other" });
    await page.reload();
    await notice.getByText(copy.pending).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    fixture.setHealth({ account_id: status.account_id });
    await page.reload();
    await button(copy.migrate).waitFor();
    for (const text of [copy.conversion, copy.backup, copy.consent, target.data_dir]) {
      assert.ok((await notice.innerText()).includes(text));
    }
    await shot("review");
    await button(copy.later).click();
    await button(copy.resume).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    await button(copy.resume).click();
    assert.deepEqual(writes, []);
    await button(copy.migrate).click();
    await notice.getByText(copy.migrating).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    await shot("pending");
    release();
    await notice.getByText(copy.rejected).waitFor();
    await shot("rejected");
    await button(copy.later).click();
    await button(copy.resume).click();
    await notice.getByText(copy.rejected).waitFor();
    assert.equal(await button(copy.migrate).count(), 0);
    await shot("resume-rejected");
    const expected = ["POST", "1", target];
    for (const count of [1, 2]) {
      await button(copy.retry).click();
      await button(copy.migrate).waitFor();
      assert.deepEqual(writes, Array(count).fill(expected));
      await button(copy.migrate).click();
      if (count === 1) {
        await notice.getByText(copy.uncertain).waitFor();
        await shot("uncertain");
      }
    }
    await button(copy.open).waitFor();
    assert.deepEqual(writes, Array(3).fill(expected));
    await shot("recovered");
    Object.assign(status, { store_ready: false, unlocked: false, readiness: locked, library_destination: target });
    await page.reload();
    await button(copy.migrate).click();
    await button(copy.open).waitFor();
    assert.deepEqual(writes, Array(4).fill(expected));
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
}
