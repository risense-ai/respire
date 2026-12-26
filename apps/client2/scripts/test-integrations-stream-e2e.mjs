import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const screenshots = resolve(process.env.RESPIRE_INTEGRATIONS_SCREENSHOT_DIR || "output/issue338/screenshots");
const ids = ["antigravity", "omp", "codex", "dsh", "pi", "magpie", "qoder", "kimi-code", "dimcode", "hermes", "workbuddy", "zcode"];
const genericPrompt = 'Configure Respire as an MCP server using command `rsrs` with arguments ["mcp"]. Preserve existing settings and verify the connection.';
let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH");
  browser = await chromium.launch({ executablePath, headless: true });
  mkdirSync(screenshots, { recursive: true });
});
after(() => browser?.close());

async function screenshot(page, filename) {
  const viewport = page.viewportSize();
  await page.setViewportSize({ width: viewport.width, height: 1200 });
  await page.locator(".view-scroll").evaluate(node => { node.scrollTop = 0; });
  await page.screenshot({ path: join(screenshots, filename), fullPage: true });
  await page.setViewportSize(viewport);
}

async function open(t, language, onboarding = false) {
  const fixture = await startModelsFixture({
    scenario: { commands: { session_import_targets: () => ({ envelope: { status: "ok", summary: {}, details: [] } }) } },
  });
  Object.assign(fixture.preferences, { language, onboardingCompleted: !onboarding, onboardingStep: onboarding ? "agents" : "done" });
  const state = { genericPrompt, targets: [
    ...ids.map(id => ({ id, name: id, capability: "plugin", detected: true, installed: false,
      prompt: `Install the official Respire plugin for ${id} following its README. Preserve existing settings and verify it works.` })),
    { id: "claude-code", name: "Claude Code", capability: "mcp", detected: true, installed: true, prompt: genericPrompt },
    { id: "absent", name: "Undetected tool", detected: false, installed: false, prompt: "Never show this" },
  ] };
  const context = await browser.newContext({ viewport: { width: 1180, height: 900 }, reducedMotion: "reduce" });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  const errors = [], calls = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.addInitScript(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async text => window.__copied.push(text) } });
  });
  await context.route("**/api/integrations-state", route => {
    calls.push(route.request().method());
    return route.fulfill({ json: { ok: true, result: state } });
  });
  await context.route("**/*", route => new URL(route.request().url()).origin === new URL(fixture.url).origin ? route.fallback() : route.abort());
  t.after(async () => {
    try { await context.close(); } finally { await fixture.close(); }
    assert.deepEqual(errors, []);
    assert.deepEqual(fixture.errors, []);
    assert.equal(calls.every(method => method === "GET"), true);
    assert.equal(fixture.requests.some(request => /integrations-(toggle|cleanup|clear)|inject-set|plugin-install/.test(request.path)), false);
  });
  await page.goto(`${fixture.url}#${onboarding ? "overview" : "injection"}`);
  const root = page.locator(onboarding ? "#onboarding" : "#view");
  await root.locator('[data-copy-install="codex"]').waitFor();
  return { fixture, state, page, root, calls };
}

for (const language of ["en", "zh"]) {
  test(`Read-only agent prompts, clipboard and focus refresh (${language})`, async t => {
    const { state, page, root, calls } = await open(t, language);
    assert.equal(await root.locator("[data-row]").count(), 13);
    assert.equal(await root.locator('[data-row="absent"]').count(), 0);
    assert.equal(await root.locator('input, [data-fold], [data-agent-toggle], [data-cleanup-legacy], [data-dev-toggle]').count(), 0);
    assert.equal(await root.locator("[data-installed]").innerText(), language === "zh" ? "\u5df2\u5b89\u88c5" : "Installed");
    assert.equal(await root.locator('[data-row="claude-code"] button').count(), 0);
    assert.equal(await root.locator('[data-copy-install="codex"]').innerText(), language === "zh" ? "\u590d\u5236\u5b89\u88c5\u63d0\u793a\u8bcd" : "Copy Install Prompt");
    for (let i = 0; i < ids.length; i++) {
      await root.locator(`[data-copy-install="${ids[i]}"]`).click();
      await page.waitForFunction(count => window.__copied.length === count, i + 1);
      assert.equal(await page.evaluate(index => window.__copied[index], i), state.targets[i].prompt);
    }
    await root.locator("[data-copy-generic]").click();
    await page.waitForFunction(() => window.__copied.length === 13);
    assert.equal(await page.evaluate(() => window.__copied.at(-1)), genericPrompt);
    await screenshot(page, `integrations-${language}.png`);
    const count = calls.length;
    state.targets[2].installed = true;
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await root.locator('[data-row="codex"] [data-installed]').waitFor();
    assert.ok(calls.length > count);
    assert.equal(await root.locator('[data-copy-install="codex"]').count(), 0);
    state.targets = [];
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await root.locator(".empty").waitFor();
    assert.equal(await root.locator("[data-row]").count(), 0);
    assert.equal(await root.locator("[data-copy-generic]").isEnabled(), true);
    await screenshot(page, `integrations-empty-${language}.png`);
    await page.locator('nav [data-page="overview"]').click();
    await page.locator(".metric").first().waitFor();
    const disposedCount = calls.length;
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    assert.equal(calls.length, disposedCount);
  });

  test(`Onboarding copies English prompts without installing (${language})`, async t => {
    const { state, fixture, page, root } = await open(t, language, true);
    assert.equal(await root.locator('input[type="checkbox"], [data-agent-apply]').count(), 0);
    await root.locator('[data-copy-install="codex"]').click();
    await page.waitForFunction(() => window.__copied.length === 1);
    assert.equal(await page.evaluate(() => window.__copied[0]), state.targets[2].prompt);
    await root.locator("[data-copy-generic]").click();
    await page.waitForFunction(() => window.__copied.length === 2);
    assert.equal(await page.evaluate(() => window.__copied[1]), genericPrompt);
    await screenshot(page, `onboarding-agents-${language}.png`);
    await root.locator("[data-finish]").click();
    await root.locator("[data-finish-import]").click();
    await root.waitFor({ state: "hidden" });
    assert.equal(fixture.preferences.onboardingCompleted, true);
  });
}

test("Focus during pending discovery queues a fresh snapshot", async t => {
  const { state, page, root } = await open(t, "en");
  const started = Promise.withResolvers(), release = Promise.withResolvers();
  t.after(() => release.resolve());
  let requests = 0;
  await page.route("**/api/integrations-state", async route => {
    requests++;
    const snapshot = structuredClone(state);
    if (requests === 1) { started.resolve(); await release.promise; }
    await route.fulfill({ json: { ok: true, result: snapshot } });
  });
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await started.promise;
  state.targets[2].installed = true;
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  release.resolve();
  await root.locator('[data-row="codex"] [data-installed]').waitFor();
  assert.equal(requests, 2);
});
