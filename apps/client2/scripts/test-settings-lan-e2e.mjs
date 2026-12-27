import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const frontend = fileURLToPath(new URL("../internal/desktop/frontend", import.meta.url));
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };
const TOKEN = "rsrs_lan_0123456789abcdef0123456789abcdef";

async function startLanFixture({ live = false } = {}) {
  const preferences = { onboardingCompleted: true, language: "en", modelMirror: "auto", proxyMode: "direct" };
  const lan = { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true, restarted: false };
  const calls = [];
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/api/ui-stream") {
      res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store", Connection: "keep-alive" });
      // A live stream keeps background polling out of the deferred-response test.
      res.write(live ? "event: ui-state\ndata: {}\n\n" : ": keepalive\n\n");
      req.on("close", () => res.end());
      return;
    }
    if (!url.pathname.startsWith("/api/")) {
      if (url.pathname === "/wails/runtime.js") {
        res.writeHead(200, { "Content-Type": "text/javascript" }).end();
        return;
      }
      if (url.pathname === "/favicon.ico") {
        res.writeHead(204).end();
        return;
      }
      const rel = url.pathname === "/" ? "workspace.html" : decodeURIComponent(url.pathname.slice(1));
      const target = resolve(frontend, rel);
      if (target !== frontend && !target.startsWith(frontend + sep)) {
        res.writeHead(404).end();
        return;
      }
      const data = await readFile(target);
      res.writeHead(200, { "Content-Type": types[extname(target)] || "application/octet-stream" }).end(data);
      return;
    }
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
    calls.push({ path: url.pathname, body });
    const reply = (result) => res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify({ ok: true, result }));
    switch (url.pathname) {
      case "/api/state":
        return reply({
          connected: true,
          preferences, lan, proxy: { mode: "direct", source: "off" },
          root: "C:/fixture/root", endpoint: "http://127.0.0.1:4091",
          version: "2.0.0-test", platform: "windows/amd64",
          status: { status: "ok", summary: { data_dir: "C:/fixture/data" } },
          health: { status: "ok", instance_id: "fixture", generation: 1, capabilities: ["openapi.v1"] },
          task: { busy: false },
        });
      case "/api/preferences":
        Object.assign(preferences, body);
        return reply(preferences);
      case "/api/lan-set":
        lan.lanEnabled = Boolean(body.enabled);
        lan.lanConfigured = Boolean(body.enabled);
        lan.restarted = true;
        return reply({ ...lan });
      case "/api/lan-token-reset":
        lan.lanTokenSource = "hash";
        return reply({ token: TOKEN, lanTokenSource: "hash", displayedOnce: true });
      case "/api/lan-token-revoke":
        lan.lanTokenSource = "none";
        return reply({ revoked: true, lanTokenSource: "none" });
      case "/api/operations":
        return reply([]);
      case "/api/integrations-state": return reply({ targets: [], genericPrompt: "Configure Respire using rsrs mcp." });
      case "/api/host-config":
        return reply({ diary_mode: "manual" });
      default:
        return reply({});
    }
  });
  await new Promise((ok, fail) => { server.once("error", fail); server.listen(0, "127.0.0.1", ok); });
  return {
    url: `http://127.0.0.1:${server.address().port}/`, calls,
    close: () => new Promise((ok) => { server.close(ok); server.closeAllConnections(); }),
  };
}

let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
  browser = await chromium.launch({ executablePath, headless: true });
});
after(() => browser?.close());

test("overlapping stale refresh preserves the one-time LAN token until a fresh state arrives", async (t) => {
  const fixture = await startLanFixture({ live: true });
  const context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  let releaseStale, releaseFresh;
  const staleGate = new Promise(resolve => { releaseStale = resolve; });
  const freshGate = new Promise(resolve => { releaseFresh = resolve; });
  t.after(async () => {
    releaseStale(); releaseFresh();
    try { await context.close(); } finally { await fixture.close(); }
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.addInitScript(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async value => { window.__copied.push(value); } },
      configurable: true,
    });
  });
  await page.goto(`${fixture.url}#injection`);
  await page.locator("[data-lan-panel]").waitFor();
  await page.waitForFunction(() => document.querySelector("#connection-label")?.textContent === "Runtime connected");
  let states = 0, staleStarted;
  const started = new Promise(resolve => { staleStarted = resolve; });
  await page.route("**/api/state", async route => {
    const pass = ++states;
    const response = await route.fetch();
    const snapshot = await response.json();
    if (pass === 1) {
      assert.equal(snapshot.result.lan.lanTokenSource, "none");
      staleStarted();
      await staleGate;
    } else if (pass === 2) {
      assert.equal(snapshot.result.lan.lanTokenSource, "hash");
      await freshGate;
    }
    await route.fulfill({ response, json: snapshot });
  });
  await page.locator("#refresh").click();
  await started;
  const reset = page.locator("[data-lan-token-reset]");
  const once = page.locator("[data-lan-token-once]");
  await reset.click();
  await once.waitFor({ state: "visible" });
  const freshRequest = page.waitForRequest(request => new URL(request.url()).pathname === "/api/state");
  releaseStale();
  await freshRequest;
  assert.equal(await once.isVisible(), true, "stale state must not clear the token");
  assert.equal(await page.locator("[data-lan-token-value]").innerText(), TOKEN);
  assert.equal(await reset.isDisabled(), true, "mutation refresh must await the fresh state");
  await page.locator("[data-lan-token-copy]").click();
  assert.equal(await page.evaluate(() => window.__copied.at(-1)), TOKEN);
  releaseFresh();
  await page.waitForFunction(() => !document.querySelector("[data-lan-token-reset]")?.disabled);
  assert.equal(await once.isVisible(), true);
  assert.equal(await page.locator("[data-lan-token-value]").innerText(), TOKEN);
  assert.equal(await page.locator("[data-lan-token-revoke]").isEnabled(), true);
  await page.locator("[data-lan-token-copy]").click();
  assert.equal(await page.evaluate(() => window.__copied.at(-1)), TOKEN);
  assert.equal(states, 2, "overlapping callers must share one fresh pass");
  assert.deepEqual(errors, []);
});

test("LAN sharing panel toggles, generates one-time token, copies, translates, dismisses, and revokes", async (t) => {
  const fixture = await startLanFixture();
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  t.after(async () => {
    try { await context.close(); } finally { await fixture.close(); }
    assert.deepEqual(errors, []);
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  await page.addInitScript(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (v) => { window.__copied.push(v); } },
      configurable: true,
    });
  });
  page.on("pageerror", (err) => errors.push(err.stack || err.message));
  page.on("console", (msg) => { if (msg.type() === "error") errors.push(msg.text()); });

  await page.goto(`${fixture.url}#settings`);
  await page.locator('[data-pref-group="language"]').waitFor();
  assert.equal(await page.locator("[data-lan-panel]").count(), 0, "Settings must not contain LAN controls");
  await page.locator('nav [data-page="injection"]').click();
  const panel = page.locator("[data-lan-panel]");
  await panel.waitFor();
  await panel.scrollIntoViewIfNeeded();

  const toggle = page.locator("[data-lan-toggle]");
  assert.equal(await panel.getAttribute("data-mcp-panel"), "1");
  assert.equal(await panel.locator("h2").innerText(), "MCP & LAN Access");
  const status = page.locator("[data-mcp-status]");
  const revoke = page.locator("[data-lan-token-revoke]");
  const once = page.locator("[data-lan-token-once]");

  assert.equal(await toggle.isChecked(), false);
  assert.match(await status.innerText(), /Disabled \(127\.0\.0\.1 only\)/);
  assert.match(await status.innerText(), /Not configured/);
  assert.equal(await revoke.isDisabled(), true);

  await panel.locator("[data-copy-local-mcp]").click();
  assert.deepEqual(JSON.parse(await page.evaluate(() => window.__copied.at(-1))), {
    mcpServers: { respire: { type: "http", url: "http://127.0.0.1:4091/mcp" } },
  });

  await toggle.click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("Enabled (0.0.0.0)"));

  await page.locator("[data-lan-token-reset]").click();
  await once.waitFor({ state: "visible" });
  assert.equal((await page.locator("[data-lan-token-value]").innerText()).trim(), TOKEN);
  assert.match(await status.innerText(), /Configured \(stored hash\)/);
  assert.equal(await revoke.isDisabled(), false);

  await page.locator("[data-lan-token-copy]").click();
  assert.equal(await page.evaluate(() => window.__copied.at(-1)), TOKEN);
  await panel.locator("[data-lan-token-copy-mcp]").click();
  assert.deepEqual(JSON.parse(await page.evaluate(() => window.__copied.at(-1))), {
    mcpServers: { respire: { type: "http", url: "http://<LAN_IP>:4091/mcp", headers: { Authorization: `Bearer ${TOKEN}` } } },
  });
  const leaked = await page.evaluate((tok) =>
    Object.values(localStorage).some((v) => v.includes(tok)) ||
    Object.values(sessionStorage).some((v) => v.includes(tok)), TOKEN);
  assert.equal(leaked, false);

  const shotDir = process.env.RESPIRE_LAN_SCREENSHOT_DIR;
  if (shotDir) await panel.screenshot({ path: join(shotDir, "lan-settings-en.png") });

  await page.locator("[data-lan-token-dismiss]").click();
  await once.waitFor({ state: "hidden" });
  assert.equal(await once.innerHTML(), "");
  await panel.locator("[data-copy-lan-mcp]").click();
  assert.equal(JSON.parse(await page.evaluate(() => window.__copied.at(-1))).mcpServers.respire.headers.Authorization, "Bearer <YOUR_LAN_TOKEN>");

  await revoke.click();
  await page.locator('dialog[open] button[type="submit"]').click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("Not configured"));
  assert.equal(await revoke.isDisabled(), true);

  await toggle.click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("Disabled (127.0.0.1 only)"));

  await page.locator('nav [data-page="settings"]').click();
  await page.locator('[data-pref-group="language"] [data-pref-opt="zh"]').click();
  await page.waitForFunction(() => document.documentElement.lang === "zh-CN");
  assert.equal(await page.locator("[data-lan-panel]").count(), 0);
  await page.locator('nav [data-page="injection"]').click();
  await page.waitForFunction(() => document.querySelector("[data-lan-panel] h2")?.textContent === "MCP \u4e0e\u5c40\u57df\u7f51\u63a5\u5165");
  assert.equal(await toggle.getAttribute("aria-label"), "\u5141\u8bb8\u5c40\u57df\u7f51\u8bbe\u5907\u4e0e Agent \u63a5\u5165");
  await toggle.click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("\u5df2\u542f\u7528 (0.0.0.0)"));
  await page.locator("[data-lan-token-reset]").click();
  await once.waitFor({ state: "visible" });
  assert.equal((await page.locator("[data-lan-token-value]").innerText()).trim(), TOKEN);
  if (shotDir) await panel.screenshot({ path: join(shotDir, "lan-settings-zh.png") });

  await page.locator("[data-lan-token-dismiss]").click();
  await once.waitFor({ state: "hidden" });
  await revoke.click();
  await page.locator('dialog[open] button[type="submit"]').click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("\u672a\u914d\u7f6e"));
  await toggle.click();
  await page.waitForFunction(() => document.querySelector("[data-mcp-status]")?.innerText.includes("\u5df2\u5173\u95ed"));

  assert.ok(fixture.calls.some((c) => c.path === "/api/lan-set" && c.body.enabled === true));
  assert.ok(fixture.calls.some((c) => c.path === "/api/lan-set" && c.body.enabled === false));
});
