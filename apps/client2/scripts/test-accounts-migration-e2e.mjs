import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { before, after, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { loadPlaywright, findChromium } from "./test-models-e2e.mjs";

const screenshots = resolve(process.env.RESPIRE_ACCOUNTS_SCREENSHOT_DIR || "output/issue336/screenshots");
const ok = (details = [], summary = {}) => ({ envelope: { status: "ok", summary, details } });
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
  test("Issue 336: account, space and JSON migration workflows (" + language + ")", { timeout: 60000 }, async t => {
    let account = "main", space = "main", selectedFile = "/fixture/memories.json";
    const profiles = ["main", "online", "unused"];
    const spaces = ["main", "research", "discard"];
    const members = [{ session_id: "device-1", device_name: "Read-only device", readonly: true },
      { session_id: "device-2", device_name: "Editor device", readonly: false }];
    const state = { serverAddress: "https://fixture.invalid" };
    const commandCalls = [];
    const commands = {};
    const command = (name, run = () => ok()) => {
      commands[name] = args => { commandCalls.push({ name, args, account, space }); return run(args); };
    };
    command("account_list", () => ok(profiles.map(name => ({ name, current: account === name }))));
    command("account_use", ({ name }) => { account = name; return ok(); });
    command("account_remove", ({ name }) => { profiles.splice(profiles.indexOf(name), 1); return ok(); });
    command("space_list", () => ok(spaces.map(name => ({ name, current: space === name, is_main: name === "main" }))));
    command("space_use", ({ name }) => { space = name; return ok(); });
    command("space_create", ({ name }) => { spaces.push(name); return ok(); });
    command("space_join", ({ code }) => { assert.equal(code, "fixture-invite"); spaces.push("joined"); return ok(); });
    command("space_remove", ({ name }) => { spaces.splice(spaces.indexOf(name), 1); return ok(); });
    command("space_invite", () => ok({ code: "fixture-invite" }));
    command("space_members", () => ok(members));
    command("space_kick", ({ session }) => { members.splice(members.findIndex(m => m.session_id === session), 1); return ok(); });
    command("space_kick_all", () => { members.length = 0; return ok(); });
    for (const name of ["sync", "sync_conflicts", "server_set", "autosync_set", "agent_config", "memory_export", "memory_import"]) command(name);
    const fixture = await startModelsFixture({ scenario: { state, commands, operations: [],
      status: { session: { user: "Fixture account", has_local_keys: true, has_token: true }, autosync: false },
      fileDialog: () => selectedFile,
    } });
    fixture.preferences.language = language;
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, reducedMotion: "reduce" });
    const errors = [];
    const page = await context.newPage();
    page.setDefaultTimeout(7000);
    page.on("pageerror", error => errors.push(error.message));
    await context.route("**/*", route => new URL(route.request().url()).origin === new URL(fixture.url).origin
      ? route.continue() : route.abort());
    t.after(async () => {
      try { await context.close(); } finally { await fixture.close(); }
      assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
    });
    const count = name => commandCalls.filter(call => call.name === name).length;
    async function waitCount(name, n) {
      await page.waitForFunction(() => !document.querySelector("#view [data-account='export']")?.disabled);
      const deadline = Date.now() + 7000;
      while (count(name) !== n && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 10));
      assert.equal(count(name), n, name);
    }
    async function submit() { await page.locator("dialog[open]").last().locator("button[type=submit]").click(); }
    async function clickConfirm(selector) { await page.locator(selector).click(); await submit(); }
    async function form(selector, values) {
      await page.locator(selector).click();
      for (const [name, value] of Object.entries(values)) await page.locator("dialog[open] [name='" + name + "']").fill(value);
      await submit();
    }
    await page.goto(fixture.url + "#accounts");
    await page.locator('[data-use="online"]').waitFor();
    assert.equal(await page.locator("html").getAttribute("lang"), language === "zh" ? "zh-CN" : "en");
    const advanced = page.locator("[data-session] details");
    assert.equal(await advanced.getAttribute("open"), null);
    assert.equal(await page.locator('[data-auth="reset"]').isVisible(), false);
    assert.equal(await page.locator('[data-account="export"]').isVisible(), true);
    assert.equal(await page.locator('[data-account="import"]').isVisible(), true);
    assert.equal(await page.locator('[data-account="migration"], [data-account="migrate"], [data-auth="recover"], [data-file], [data-pref-file]').count(), 0);
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({ path: join(screenshots, "accounts-" + language + ".png"), fullPage: true });
    // Cancellation never submits an operation.
    selectedFile = "";
    await page.locator('[data-account="export"]').click();
    await page.locator('[data-account="export"]').waitFor({ state: "visible" });
    selectedFile = "/fixture/memories.json";
    await page.locator('[data-account="import"]').click();
    await page.locator("dialog[open]").waitFor();
    await page.keyboard.press("Escape");
    assert.equal(count("memory_export"), 0); assert.equal(count("memory_import"), 0);
    await page.locator('[data-account="export"]').click(); await waitCount("memory_export", 1);
    assert.equal(commandCalls.find(call => call.name === "memory_export").account, "main");
    await clickConfirm('[data-use="online"]'); await waitCount("account_use", 1);
    await page.locator('[data-space-use="research"]').click(); await waitCount("space_use", 1);
    await clickConfirm('[data-account="import"]'); await waitCount("memory_import", 1);
    assert.deepEqual(commandCalls.find(call => call.name === "memory_import"), {
      name: "memory_import", args: { path: "/fixture/memories.json" }, account: "online", space: "research",
    });
    await clickConfirm('[data-account-remove="unused"]'); await waitCount("account_remove", 1);
    await page.locator('[data-account-remove="unused"]').waitFor({ state: "detached" });
    await form('[data-space="create"]', { value: "created" }); await waitCount("space_create", 1);
    await page.locator('[data-space-use="created"]').waitFor();
    await form('[data-space="join"]', { value: "fixture-invite" }); await waitCount("space_join", 1);
    await page.locator('[data-space-use="joined"]').waitFor();
    await clickConfirm('[data-space-remove="discard"]'); await waitCount("space_remove", 1);
    await page.locator('[data-space-remove="discard"]').waitFor({ state: "detached" });
    await page.locator('[data-space="invite"]').click();
    await page.locator('dialog[open] [name="note"]').fill("Fixture viewer");
    await page.locator('dialog[open] [name="readonly"]').check();
    await submit(); await waitCount("space_invite", 1);
    assert.deepEqual(commandCalls.find(call => call.name === "space_invite").args, { note: "Fixture viewer", readonly: true });
    await page.locator("dialog[open] textarea").waitFor();
    await page.keyboard.press("Escape");
    await page.locator("dialog[open] textarea").waitFor({ state: "detached" });
    await page.locator('[data-space="members"]').click();
    await page.locator('[data-kick="device-1"]').waitFor();
    assert.equal(await page.locator('[data-members] li').count(), 2);
    await clickConfirm('[data-kick="device-1"]'); await waitCount("space_kick", 1);
    await page.locator('[data-kick="device-1"]').waitFor({ state: "detached" });
    await clickConfirm("[data-kick-all]"); await waitCount("space_kick_all", 1);
    await page.locator("[data-members] li").waitFor({ state: "detached" });
    await page.keyboard.press("Escape");
    await page.locator('[data-account="sync"]').click(); await waitCount("sync", 1);
    await page.locator('[name="autosync"]').check();
    await page.locator('[data-sync] button[type="submit"]').click(); await waitCount("autosync_set", 1);
    assert.equal(commandCalls.find(call => call.name === "autosync_set").args.enabled, true);
    await advanced.locator("summary").click();
    await page.locator('[name="addr"]').fill("https://self-hosted.invalid");
    await page.locator('[data-server] button[type="submit"]').click(); await waitCount("server_set", 1);
    await page.locator('[data-account="conflicts"]').click(); await waitCount("sync_conflicts", 1);
    for (const kind of ["login", "register", "reset", "forget"]) {
      await page.locator('[data-auth="' + kind + '"]').click();
      await page.locator("dialog[open]").waitFor();
      await page.keyboard.press("Escape");
    }
    await page.locator("#view").evaluate(node => { node.scrollTop = 0; });
    await page.screenshot({ path: join(screenshots, "accounts-advanced-" + language + ".png"), fullPage: true });
    await page.goto(fixture.url + "#settings");
    await page.locator('[data-runtime]').waitFor();
    assert.equal(await page.locator('[data-file], [data-pref-file]').count(), 0);
  });
}
