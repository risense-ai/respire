import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const screenshots = resolve(process.env.RESPIRE_RETIREMENT_SCREENSHOT_DIR || "output/issue335/screenshots");
const ok = (details = [], summary = {}) => ({ envelope: { status: "ok", summary, details } });
let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
  browser = await chromium.launch({ executablePath, headless: true });
  mkdirSync(screenshots, { recursive: true });
});
after(() => browser?.close());

async function open(t, language, { onboarding = false, commands = {} } = {}) {
  const memory = { id: "retirement-memory", title: "Retained memory tools", content: "Issue 335 fixture body",
    kind: "context", importance: "important", tags: [], updated_at: "2026-12-01T00:00:00Z" };
  const fixture = await startModelsFixture({ scenario: {
    status: { unlocked: true }, operations: [], commands: {
      account_list: () => ok([]),
      space_list: () => ok([{ id: "main", name: "Fixture space", current: true }]),
      capabilities: () => ok(),
      memory_revision: () => ok([], { revision: "retirement" }),
      memory_list: () => ok([memory]),
      memory_show: ({ id }) => { assert.equal(id, memory.id); return ok({ entry: memory }); },
      ...commands,
    },
  } });
  Object.assign(fixture.preferences, { language, onboardingCompleted: !onboarding, onboardingStep: onboarding ? "agents" : "done" });
  const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, reducedMotion: "reduce" });
  const errors = [];
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  page.on("pageerror", error => errors.push(error.message));
  page.on("console", message => { if (message.type() === "error") errors.push(message.text()); });
  // All application traffic must stay on the fixture server.
  await context.route("**/*", route => new URL(route.request().url()).origin === new URL(fixture.url).origin
    ? route.continue() : route.abort());
  t.after(async () => {
    try { await context.close(); } finally { await fixture.close(); }
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
  return { fixture, page, context };
}

async function shot(page, name, language) {
  await page.evaluate(() => document.fonts.ready);
  const path = join(screenshots, `${name}-${language}.png`);
  await page.screenshot({ path, fullPage: true });
  console.log(`Screenshot: ${path}`);
}

async function completed(page, fixture) {
  await page.locator("#onboarding").waitFor({ state: "hidden" });
  assert.equal(fixture.preferences.onboardingCompleted, true);
  assert.equal(fixture.preferences.onboardingStep, "done");
  assert.equal(await page.locator(".wizard-resume-pill").count(), 0);
  assert.equal(await page.locator('#onboarding [data-finish-import], #onboarding [data-session-import]').count(), 0);
  const writes = fixture.requests.filter(request => request.path === "/api/preferences" && request.body?.onboardingCompleted);
  assert.equal(writes.length, 1, "Completion must be persisted exactly once");
  assert.equal(fixture.requests.some(request => request.path === "/api/execute" && request.body?.name.startsWith("session_import")), false);
}

for (const language of ["en", "zh"]) {
  test(`Issue 335: retired navigation and memory dump tools stay absent (${language})`, { timeout: 30000 }, async t => {
    const { fixture, page } = await open(t, language);
    await page.goto(`${fixture.url}#memories`);
    await page.locator('[data-select="retirement-memory"]').first().click();
    await page.locator('.memory-reader [data-tool="purge"]').waitFor();
    assert.equal(await page.locator("html").getAttribute("lang"), language === "zh" ? "zh-CN" : "en");
    assert.equal(await page.locator('nav [data-page="organize"], nav [data-page="session-import"], nav [data-page="grants"]').count(), 0);
    assert.equal(await page.locator("nav .nav-group").count(), 2);
    const retainedPages = ["overview", "memories", "diary", "models", "accounts", "injection", "settings"];
    assert.deepEqual(await page.locator("nav [data-page]").evaluateAll(nodes => nodes.map(node => node.dataset.page)), retainedPages);
    for (const retained of retainedPages) {
      assert.equal(await page.locator(`nav [data-page="${retained}"]`).isVisible(), true);
    }
    const tools = page.locator(".memory-reader [data-tool]");
    assert.deepEqual(await tools.evaluateAll(nodes => nodes.map(node => node.dataset.tool).sort()), ["promote", "purge"]);
    assert.equal(await page.locator('.memory-reader [data-tool="promote"]').isEnabled(), true);
    assert.equal(await page.locator('.memory-reader [data-tool="purge"]').isEnabled(), true);
    await shot(page, "workspace-tools", language);
    // Open both retained actions to prove the controls are wired without mutating the fixture.
    for (const action of ["promote", "purge"]) {
      await page.locator(`.memory-reader [data-tool="${action}"]`).click();
      const dialog = page.locator("dialog[open]");
      await dialog.waitFor();
      assert.equal(await dialog.locator('button[type="submit"]').isVisible(), true);
      if (action === "purge") assert.equal(await dialog.locator('input[name="id"]').isVisible(), true);
      await page.keyboard.press("Escape");
      await dialog.waitFor({ state: "hidden" });
    }
    assert.equal(fixture.requests.some(request => request.body?.name === "memory_purge" || request.body?.name === "memory_promote"), false);
  });

  test(`Issue 335: agents Continue finishes onboarding without an import step (${language})`, { timeout: 30000 }, async t => {
    const { fixture, page } = await open(t, language, { onboarding: true });
    await page.goto(`${fixture.url}#overview`);
    await page.locator("#onboarding [data-agent-list]").waitFor();
    await shot(page, "agents-continue", language);
    await page.locator("#onboarding [data-finish]").click();
    await completed(page, fixture);
    assert.equal(fixture.requests.some(request => request.path === "/api/integrations-toggle"), false);
    await page.reload();
    await page.locator("[data-overview-summary]").waitFor();
    assert.equal(await page.locator("#onboarding").isVisible(), false);
  });

  test(`Issue 335: Continue during pending discovery discards the late result (${language})`, { timeout: 30000 }, async t => {
    const { fixture, page, context } = await open(t, language, { onboarding: true });
    let releaseDiscovery;
    const pending = new Promise(resolve => { releaseDiscovery = resolve; });
    t.after(() => releaseDiscovery());
    let started;
    const discoveryStarted = new Promise(resolve => { started = resolve; });
    let settled;
    const discoverySettled = new Promise(resolve => { settled = resolve; });
    await context.route("**/api/integrations-state", async route => {
      started();
      await pending;
      await route.fulfill({ json: { ok: true, result: { targets: [{ id: "codex", name: "codex", detected: true }] } } });
      settled();
    });
    await page.goto(`${fixture.url}#overview`);
    await discoveryStarted;
    await page.locator("#onboarding [data-finish]").click();
    await completed(page, fixture);
    releaseDiscovery();
    await discoverySettled;
    // Drain promise continuations after the actual response, exposing stale async writes.
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert.equal(await page.locator("#onboarding").isVisible(), false);
    assert.equal(await page.locator("#onboarding").textContent(), "");
    await shot(page, "agents-discovery-completed", language);
  });

  test(`Issue 335: agent Apply completes while configuration runs in background (${language})`, { timeout: 30000 }, async t => {
    const { fixture, page, context } = await open(t, language, { onboarding: true });
    const toggles = [];
    let releaseToggle;
    const pending = new Promise(resolve => { releaseToggle = resolve; });
    t.after(() => releaseToggle());
    await context.route("**/api/integrations-toggle", async route => {
      toggles.push(route.request().postDataJSON());
      await pending;
      await route.fulfill({ json: { ok: true, result: { queued: true } } });
    });
    await page.goto(`${fixture.url}#overview`);
    await page.locator('#onboarding [data-agent-target="codex"]').waitFor();
    await page.locator('#onboarding [data-agent-target="claude"]').uncheck();
    await shot(page, "agents-apply", language);
    const request = page.waitForRequest("**/api/integrations-toggle");
    await page.locator("#onboarding [data-agent-apply]").click();
    await request;
    await completed(page, fixture);
    assert.deepEqual(toggles, [{ kind: "agent", id: "codex", enable: true }]);
    const response = page.waitForResponse("**/api/integrations-toggle");
    releaseToggle();
    await response;
    await shot(page, "agents-apply-completed", language);
  });
}
