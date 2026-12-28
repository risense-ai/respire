import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { loadPlaywright, findChromium } from "./test-models-e2e.mjs";
import { EN_TO_ZH } from "../internal/desktop/frontend/ui/i18n.js";

const screenshots = resolve(process.env.RESPIRE_SYNC_SCREENSHOT_DIR || "output/issue403/screenshots");
const ok = details => ({ envelope: { status: "ok", summary: {}, details } });
for (const language of ["en", "zh"]) {
 for (const library of ["fresh", "migrated"]) {
  test("Explicit first sync binding (" + language + ", " + library + ")", async t => {
    const localize = text => language === "zh" ? EN_TO_ZH.get(text) : text;
    const user = "alpha@example.invalid";
    const target = { account_id: createHash("sha256").update(library === "fresh" ? "local" : user).digest("hex"),
      sync_account_id: createHash("sha256").update(user).digest("hex"), user,
      server: "https://sync.invalid", data_dir: "E:/fixture/Local & Private", space_id: "main",
      instance_id: "fixture", generation: 1 };
    const status = { readiness: { local: "ready", migration: "none", sync: "unbound" },
      space_id: target.space_id, data_dir: target.data_dir, account_id: "offline", local_alive: 1,
      store_ready: true, unlocked: true, session: { has_token: false } };
    const fixture = await startModelsFixture({ scenario: { status, commands: {
      account_list: () => ok([]), space_list: () => ok([]),
      login: () => ok([]),
      sync_bind: () => {
        status.readiness.sync = "ready";
        status.sync_live = { pending: 0, phase: "idle" };
        delete status.sync_binding;
        return ok([]);
      },
    } } });
    t.after(() => fixture.close());
    fixture.preferences.language = language;
    fixture.health.capabilities.push("readiness.v1");
    fixture.setHealth({ account_id: status.account_id });
    const { chromium } = loadPlaywright();
    const executablePath = findChromium(chromium);
    assert.ok(executablePath);
    const browser = await chromium.launch({ executablePath, headless: true });
    t.after(() => browser.close());
    const page = await browser.newPage({ viewport: { width: 1440, height: 1000 }, reducedMotion: "reduce" });
    await page.route("**/*", route => route.request().url().startsWith(fixture.url) ? route.continue() : route.abort());
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    page.setDefaultTimeout(5000);
    const bind = page.locator('[data-account="bind"]');
    const sync = page.locator('[data-account="sync"]');
    const dialog = page.locator("dialog[open]");
    const notice = page.locator("[data-sync-status]");
    const submit = () => dialog.locator("button[type=submit]").click();
    const calls = () => fixture.requests.filter(r => r.path === "/api/execute" && r.body.name.startsWith("sync"));
    mkdirSync(screenshots, { recursive: true });
    const capture = name => page.screenshot({ path: join(screenshots, language + "-" + library + "-bind-" + name + ".png") });
    await page.goto(fixture.url + "#accounts");
    await notice.filter({ hasText: localize("Sync not linked") }).waitFor();
    assert.ok(await bind.isHidden());
    assert.ok(await sync.isDisabled());
    await page.locator('[data-account="login"]').click();
    assert.ok((await dialog.innerText()).includes(localize(
      "Signing in may select a different account library. Your current library stays on this device. Review the selected library before linking sync.")));
    await capture("browser-login");
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "hidden" });
    for (const kind of ["login", "register"]) {
      await page.locator(`[data-auth="${kind}"]`).click();
      assert.equal(await dialog.locator("[data-login-library-disclosure]").innerText(), localize(
        "Signing in may select a different account library. Your current library stays on this device. Review the selected library before linking sync."));
      await capture(kind);
      await page.keyboard.press("Escape");
      await dialog.waitFor({ state: "hidden" });
    }
    assert.deepEqual(calls(), []);
    assert.deepEqual(fixture.requests.filter(r => r.path === "/api/execute" &&
      ["login", "auth_login", "auth_register"].includes(r.body.name)), []);
    await page.locator('[data-account="login"]').click();
    const loginResponse = page.waitForResponse(response => response.url().endsWith("/api/execute") &&
      response.request().postDataJSON()?.name === "login");
    await submit();
    await loginResponse;
    await page.waitForFunction(() => !document.querySelector('dialog[open]'));
    assert.equal(fixture.requests.filter(r => r.path === "/api/execute" && r.body.name === "login").length, 1);
    Object.assign(status, { account_id: target.account_id, session: { user, has_token: true }, sync_binding: target });
    fixture.setHealth({ account_id: target.account_id });
    await page.click("#refresh");
    await page.locator('[data-session-field="user"]').filter({ hasText: user }).waitFor();
    assert.ok(await bind.isHidden());
    fixture.health.capabilities.push("sync.bind.v1");
    await page.click("#refresh");
    await bind.waitFor();
    status.sync_binding_error = true;
    await page.click("#refresh");
    await notice.filter({ hasText: localize("Sync status unknown") }).waitFor();
    assert.ok(await bind.isHidden());
    assert.ok(await sync.isDisabled());
    await capture("account-unavailable");
    delete status.sync_binding_error;
    await page.click("#refresh");
    await bind.waitFor();
    assert.equal(await bind.innerText(), localize("Link library to sync"));
    assert.ok(await sync.isDisabled());
    await bind.click();
    for (const text of [target.user, target.data_dir, target.server, target.space_id,
      localize("Pull cloud changes first, then upload eligible local memories to this account?")]) {
      assert.ok((await dialog.innerText()).includes(text), text);
    }
    await capture("review");
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "hidden" });
    await bind.click();
    fixture.setHealth({ generation: 2 });
    status.sync_binding = { ...target, generation: 2, server: "https://changed.invalid" };
    await submit();
    await page.getByText(localize("Sync target changed. Review the account and library again."), { exact: true }).first().waitFor();
    assert.deepEqual(calls(), []);
    await page.reload();
    await bind.click();
    assert.ok((await dialog.innerText()).includes(status.sync_binding.server));
    const confirmed = status.sync_binding;
    await submit();
    await notice.filter({ hasText: localize("Sync ready") }).waitFor();
    assert.ok(await bind.isHidden());
    assert.ok(await sync.isEnabled());
    await capture("linked");
    await page.reload();
    await notice.filter({ hasText: localize("Sync ready") }).waitFor();
    assert.deepEqual(calls().map(r => [r.body.name, r.body.confirmed, r.body.args]), [["sync_bind", true, confirmed]]);
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
 }
}
