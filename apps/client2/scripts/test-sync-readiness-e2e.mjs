import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { before, after, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { loadPlaywright, findChromium } from "./test-models-e2e.mjs";
import { EN_TO_ZH } from "../internal/desktop/frontend/ui/i18n.js";

const screenshots = resolve(process.env.RESPIRE_SYNC_SCREENSHOT_DIR || "output/issue403/screenshots");
const ok = (details = []) => ({ envelope: { status: "ok", summary: {}, details } });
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
  test("Scoped sync, sign-out and explicit removal (" + language + ")", async t => {
    const localize = text => language === "zh" ? EN_TO_ZH.get(text) : text;
    const libraries = {
      alpha: [{ id: "a", title: "Retained local note", content: "Offline edit", kind: "context", tags: [] }],
      beta: [{ id: "b" }, { id: "c" }],
    };
    let active = "alpha";
    const status = {};
    const scenario = { status, commands: {
      account_list: () => ok(Object.keys(libraries).map(name => ({ name, current: name === active }))),
      space_list: () => ok([{ name: status.space_id, current: true }]),
      account_use: ({ name }) => {
        active = name;
        publish(active === "alpha" ? "unbound" : "ready");
        return ok();
      },
      logout: () => { publish("unbound"); return ok(); },
      account_remove: ({ name }) => { delete libraries[name]; return ok(); },
      capabilities: () => ok(),
      memory_list: () => ok(libraries[active]),
    } };
    const fixture = await startModelsFixture({ scenario });
    t.after(() => fixture.close());
    fixture.health.capabilities.push("readiness.v1");
    fixture.preferences.language = language;
    function publish(sync) {
      fixture.setHealth({ account_id: active });
      Object.assign(status, {
        readiness: { local: "ready", migration: "none", sync }, unlocked: true,
        account_id: active, space_id: active + "-space", data_dir: "E:/fixture/" + active,
        session: { user: active, has_token: sync !== "unbound" },
        local_alive: libraries[active].length, local_total: libraries[active].length,
        sync_live: sync === "ready" ? { phase: "idle", pending: active === "alpha" ? 7 : 0, conflicts: 0 } : undefined,
        autosync: sync === "ready" ? active === "alpha" : undefined,
      });
    }
    publish("ready");
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, reducedMotion: "reduce" });
    t.after(() => context.close());
    await context.route("**/*", route => route.request().url().startsWith(fixture.url) ? route.continue() : route.abort());
    const errors = [];
    const page = await context.newPage();
    page.on("pageerror", error => errors.push(error.message));
    page.setDefaultTimeout(5000);
    const notice = page.locator("[data-sync-status]");
    const logout = page.locator('[data-account="logout"]');
    const dialog = page.locator("dialog[open]");
    const submit = () => dialog.locator("button[type=submit]").click();
    const calls = () => fixture.requests.filter(r => r.path === "/api/execute").map(r => r.body.name);
    const capture = async name => {
      await page.evaluate(() => document.fonts.ready);
      await page.screenshot({ path: join(screenshots, language + "-" + name + ".png") });
    };
    async function verify(label, scope, count, pending, name) {
      const expected = [localize(label), scope, localize("Local memories") + " · " + count,
        localize("Pending changes") + " · " + pending].filter(Boolean).join(" / ");
      await notice.filter({ hasText: expected }).waitFor();
      assert.equal(await notice.innerText(), expected);
      for (const selector of ['[data-account="sync"]', '[name=autosync]', '[data-save-sync]', '[data-save-server]']) {
        assert.equal(await page.locator(selector).isDisabled(), pending === "—", selector);
      }
      await capture(name);
    }
    await page.goto(fixture.url + "#accounts");
    await verify("Sync ready", "alpha-space", 1, 7, "pending");
    publish("locked");
    await page.click("#refresh");
    await verify("Sync locked", "alpha-space", 1, "—", "locked");
    assert.ok(await logout.isEnabled());
    // Runtime owns unlock and expiry. Only the published status changes here.
    publish("ready");
    await page.click("#refresh");
    await verify("Sync ready", "alpha-space", 1, 7, "unlocked");
    delete status.account_id;
    await page.click("#refresh");
    await verify("Sync status unknown", null, "—", "—", "missing-owner");
    assert.ok(await logout.isDisabled());
    publish("ready");
    fixture.setHealth({ account_id: "" });
    await page.click("#refresh");
    await verify("Sync status unknown", null, "—", "—", "missing-health-owner");
    assert.ok(await logout.isDisabled());
    fixture.setHealth({ account_id: "beta" });
    await page.click("#refresh");
    await verify("Sync status unknown", null, "—", "—", "mismatch");
    publish("unavailable");
    await page.click("#refresh");
    await verify("Sync unavailable", "alpha-space", 1, "—", "expired");
    await logout.click();
    assert.ok((await dialog.innerText()).includes(localize("Signing out keeps this library and pending changes on this device. Removing a local library is a separate action.")));
    await capture("confirm-sign-out");
    await submit();
    await verify("Sync not linked", "alpha-space", 1, "—", "signed-out");
    assert.ok(await logout.isDisabled());
    fixture.setHealth({ instance_id: "restarted", generation: 2 });
    await page.reload();
    await verify("Sync not linked", "alpha-space", 1, "—", "restart");
    await page.click('[data-use="beta"]');
    await submit();
    await verify("Sync ready", "beta-space", 2, 0, "switch");
    scenario.statusError = "Fixture status unavailable";
    await page.click("#refresh");
    await verify("Sync status unknown", null, "—", "—", "unknown");
    delete scenario.statusError;
    await page.click('[data-use="alpha"]');
    await submit();
    await verify("Sync not linked", "alpha-space", 1, "—", "return");
    await page.click('[data-account-remove="beta"]');
    await dialog.waitFor();
    await capture("remove");
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "hidden" });
    assert.deepEqual(calls().filter(name => /logout|remove|account_use|sync/.test(name)), ["logout", "account_use", "account_use"]);
    await page.click('[data-account-remove="beta"]');
    await submit();
    await page.locator('[data-account-remove="beta"]').waitFor({ state: "hidden" });
    assert.deepEqual(Object.keys(libraries), ["alpha"]);
    await page.click('nav [data-page="memories"]');
    await page.getByText("Retained local note", { exact: true }).first().waitFor();
    await capture("retained");
    await page.goto(fixture.url + "#overview");
    await page.waitForSelector('[data-command="sync"]:disabled', { state: "attached" });
    await page.goto(fixture.url + "quickpanel.html");
    await page.waitForSelector("#qp-sync:disabled");
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
}
