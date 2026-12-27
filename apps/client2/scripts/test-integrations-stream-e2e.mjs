import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const screenshots = resolve(process.env.RESPIRE_INTEGRATIONS_SCREENSHOT_DIR || "output/issue338/screenshots");
const ids = ["antigravity", "omp", "codex", "dsh", "pi", "magpie", "qoder", "kimi-code", "dimcode", "hermes", "workbuddy", "zcode",
  "claude-desktop", "cursor", "windsurf", "vscode", "opencode", "zed"];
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
  const state = { mcp: { localUrl: "http://127.0.0.1:15169/mcp", lanUrl: "http://192.0.2.10:15169/mcp" }, genericPrompt, targets: [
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
  for (const target of state.targets.filter(target => target.detected)) {
    const icon = root.locator(`[data-row="${target.id}"] .ag-icon`);
    assert.equal(await icon.locator("img, svg").count(), 1, `${target.id} must render a logo`);
    assert.equal(await icon.evaluate(node => [...node.childNodes].some(child => child.nodeType === Node.TEXT_NODE && child.textContent.trim())), false,
      `${target.id} must not render a letter fallback`);
    const img = icon.locator("img");
    if (await img.count()) {
      await img.evaluate(node => node.decode());
      assert.equal(await img.evaluate(node => node.naturalWidth > 0 && node.naturalHeight > 0), true, `${target.id} image must load`);
    }
  }
  return { fixture, state, page, root, calls };
}

for (const language of ["en", "zh"]) {
  test(`Read-only agent prompts, clipboard and focus refresh (${language})`, async t => {
    const { state, page, root, calls } = await open(t, language);
    assert.equal(await root.locator("[data-row]").count(), 19);
    assert.equal(await root.locator('[data-row="absent"]').count(), 0);
    assert.equal(await root.locator('[data-agents] input, [data-fold], [data-agent-toggle], [data-cleanup-legacy], [data-dev-toggle]').count(), 0);
    assert.equal(await root.locator("[data-installed]").innerText(), language === "zh" ? "\u5df2\u5b89\u88c5" : "Installed");
    assert.equal(await root.locator('[data-row="claude-code"] button').count(), 0);
    assert.equal(await root.locator('[data-copy-install="codex"]').innerText(), language === "zh" ? "\u590d\u5236\u5b89\u88c5\u63d0\u793a\u8bcd" : "Copy Install Prompt");
    for (let i = 0; i < ids.length; i++) {
      await root.locator(`[data-copy-install="${ids[i]}"]`).click();
      await page.waitForFunction(count => window.__copied.length === count, i + 1);
      assert.equal(await page.evaluate(index => window.__copied[index], i), state.targets[i].prompt);
    }
    await root.locator("[data-copy-generic]").click();
    await page.waitForFunction(count => window.__copied.length === count, ids.length + 1);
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

  test(`HTTP MCP configuration and one-time LAN token (${language})`, async t => {
    const { state, fixture, page, root } = await open(t, language);
    const mcp = root.locator('[data-mcp-panel="1"]');
    assert.ok((await mcp.innerText()).includes(state.mcp.localUrl));
    const copiedConfig = async selector => {
      const count = await page.evaluate(() => window.__copied.length);
      await mcp.locator(selector).click();
      await page.waitForFunction(value => window.__copied.length === value + 1, count);
      return JSON.parse(await page.evaluate(() => window.__copied.at(-1)));
    };
    assert.deepEqual(await copiedConfig('[data-copy-local-mcp]'), {
      mcpServers: { respire: { type: "http", url: state.mcp.localUrl } },
    });
    assert.equal(await page.locator('#notice > span').innerText(), language === "zh"
      ? "\u5df2\u590d\u5236\u672c\u673a MCP \u914d\u7f6e\u3002" : "MCP configuration copied.");
    assert.equal(await mcp.locator('[data-lan-toggle]').isChecked(), false);
    await mcp.locator('[data-lan-toggle]').check();
    await page.waitForFunction(() => !document.querySelector('[data-lan-toggle]').disabled);
    assert.deepEqual(fixture.requests.find(request => request.path === "/api/lan-set")?.body, { enabled: true });
    assert.ok((await mcp.innerText()).includes(state.mcp.lanUrl));
    assert.deepEqual(await copiedConfig('[data-copy-lan-mcp]'), {
      mcpServers: { respire: { type: "http", url: state.mcp.lanUrl, headers: { Authorization: "Bearer <YOUR_LAN_TOKEN>" } } },
    });
    await mcp.locator('[data-lan-token-reset]').click();
    await mcp.locator('[data-lan-token-value]').waitFor();
    const token = await mcp.locator('[data-lan-token-value]').innerText();
    assert.equal(token, "synthetic-lan-token-1");
    const lanConfig = { mcpServers: { respire: { type: "http", url: state.mcp.lanUrl, headers: { Authorization: `Bearer ${token}` } } } };
    assert.deepEqual(await copiedConfig('[data-lan-token-copy-mcp]'), lanConfig);
    assert.deepEqual(await copiedConfig('[data-copy-lan-mcp]'), lanConfig);
    await mcp.locator('[data-lan-token-copy]').click();
    await page.waitForFunction(value => window.__copied.at(-1) === value, token);
    assert.equal(await page.evaluate(value => [localStorage, sessionStorage].some(storage => Object.values(storage).some(text => text.includes(value))), token), false);
    await screenshot(page, `mcp-server-${language}.png`);
    await mcp.locator('[data-lan-token-dismiss]').click();
    assert.equal(await mcp.locator('[data-lan-token-once]').isVisible(), false);
    assert.equal((await copiedConfig('[data-copy-lan-mcp]')).mcpServers.respire.headers.Authorization, "Bearer <YOUR_LAN_TOKEN>");
    await mcp.locator('[data-lan-token-reset]').click();
    await page.locator('dialog[open] button[type="submit"]').click();
    await mcp.locator('[data-lan-token-value]').waitFor();
    assert.equal(await mcp.locator('[data-lan-token-value]').innerText(), "synthetic-lan-token-2");
    await mcp.locator('[data-lan-token-revoke]').click();
    await page.locator('dialog[open] button[type="submit"]').click();
    await page.waitForFunction(() => document.querySelector('[data-lan-token-once]').hidden);
    assert.equal(await mcp.locator('[data-lan-token-revoke]').isEnabled(), false);
    await mcp.locator('[data-lan-toggle]').uncheck();
    await page.waitForFunction(() => !document.querySelector('[data-lan-toggle]').disabled);
    assert.deepEqual(fixture.requests.filter(request => request.path === "/api/lan-set").at(-1)?.body, { enabled: false });
    await mcp.locator('[data-lan-token-reset]').click();
    await mcp.locator('[data-lan-token-value]').waitFor();
    // Another local client can revoke the token while this view stays mounted.
    const revoked = await page.request.post(`${fixture.url}api/lan-token-revoke`, { data: {} });
    assert.equal(revoked.ok(), true);
    await page.locator('#refresh').click();
    await page.waitForFunction(() => document.querySelector('[data-lan-token-once]').hidden);
    assert.equal((await copiedConfig('[data-copy-lan-mcp]')).mcpServers.respire.headers.Authorization, "Bearer <YOUR_LAN_TOKEN>");
    await mcp.locator('[data-lan-token-reset]').click();
    await mcp.locator('[data-lan-token-value]').waitFor();
    await page.locator('nav [data-page="overview"]').click();
    await page.locator('nav [data-page="injection"]').click();
    await page.locator('[data-mcp-panel]').waitFor();
    assert.equal(await page.locator('[data-lan-token-value]').count(), 0);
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
