import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const frontend = fileURLToPath(new URL("../internal/desktop/frontend", import.meta.url));
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };

async function startFixture({ streamStatus = 200, holdToggleMs = 0 } = {}) {
  const preferences = { onboardingCompleted: true, language: "en", modelMirror: "auto", proxyMode: "direct" };
  const integrations = {
    cli: { enabled: true, installed: true, version: "2.0.2", path: "C:/fixture/bin/rsrs.exe", shellPathConfigured: true, busy: false },
    mcp: { enabled: true, endpoint: "http://127.0.0.1:15169/mcp", configJson: '{"mcpServers":{"respire":{"url":"http://127.0.0.1:15169/mcp"}}}', busy: false },
    activity: { enabled: true },
    legacyPrompts: { count: 1, targets: ["claude"] },
    targets: [
      { id: "codex", name: "codex", capability: "plugin", detected: true, enabled: false, busy: false, auto: true },
      { id: "claude", name: "claude code", capability: "mcp", detected: true, enabled: true, busy: false, detail: "~/.claude.json" },
      { id: "grok", name: "grok build", capability: "mcp", detected: false, enabled: false, busy: false },
    ],
  };
  const calls = [];
  const streams = new Set();
  const pushUI = () => {
    const payload = JSON.stringify({
      desktop: {
        connected: true, preferences, version: "2.1.0-1p-preview", platform: "windows/amd64",
        lan: { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true },
        proxy: { mode: "direct", source: "off" },
        bootstrap: { payload: { cli_version: "2.0.2", runtime_version: "2.0.3" } },
        health: { status: "ok", bin: "2.0.3", capabilities: ["openapi.v1"] },
        task: { busy: false },
      },
      status: { status: "ok", summary: { local_alive: 128, workspace: "normal", sync_live: { phase: "idle", pending: 0, conflicts: 0 } } },
      statusScope: "|fixture",
      statusError: "",
      integrations,
    });
    for (const res of streams) res.write(`event: ui-state\ndata: ${payload}\n\n`);
  };
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/api/ui-stream") {
      if (streamStatus !== 200) {
        res.writeHead(streamStatus).end();
        return;
      }
      res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store", Connection: "keep-alive" });
      streams.add(res);
      pushUI();
      req.on("close", () => streams.delete(res));
      return;
    }
    if (!url.pathname.startsWith("/api/")) {
      if (url.pathname === "/wails/runtime.js") { res.writeHead(200, { "Content-Type": "text/javascript" }).end(); return; }
      if (url.pathname === "/favicon.ico") { res.writeHead(204).end(); return; }
      const rel = url.pathname === "/" ? "workspace.html" : decodeURIComponent(url.pathname.slice(1));
      const target = resolve(frontend, rel);
      if (target !== frontend && !target.startsWith(frontend + sep)) { res.writeHead(404).end(); return; }
      res.writeHead(200, { "Content-Type": types[extname(target)] || "application/octet-stream" }).end(await readFile(target));
      return;
    }
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
    calls.push({ path: url.pathname, body });
    const reply = (result, code = 200) => res.writeHead(code, { "Content-Type": "application/json" }).end(JSON.stringify({ ok: true, result }));
    switch (url.pathname) {
      case "/api/state":
        return reply({
          connected: true, preferences, version: "2.1.0-1p-preview", platform: "windows/amd64",
          lan: { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true },
          proxy: { mode: "direct", source: "off" },
          bootstrap: { payload: { cli_version: "2.0.2", runtime_version: "2.0.3" } },
          health: { status: "ok", bin: "2.0.3", capabilities: ["openapi.v1"] },
          task: { busy: false },
        });
      case "/api/runtime-status":
        return reply({ status: "ok", summary: { local_alive: 128, workspace: "normal", sync_live: { phase: "idle", pending: 0, conflicts: 0 } } });
      case "/api/preferences":
        Object.assign(preferences, body);
        return reply(preferences);
      case "/api/integrations-state":
        return reply(integrations);
      case "/api/integrations-toggle": {
        const row = integrations.targets.find((t) => t.id === body.id);
        if (row) {
          row.enabled = body.enable;
          row.busy = true;
          row.jobId = "int-1";
          row.jobState = "running";
          row.progress = 60;
          row.jobMessage = "Installing plugin via Agent CLI...";
        }
        reply({ queued: true, jobId: "int-1" }, 202);
        const finish = () => {
          if (row) {
            row.busy = false;
            row.jobState = "done";
            row.progress = 100;
            row.jobMessage = body.enable ? "Plugin connected" : "Disconnected";
          }
          pushUI();
        };
        if (holdToggleMs > 0) setTimeout(finish, holdToggleMs);
        else setTimeout(finish, 180);
        return;
      }
      case "/api/integrations-cleanup-legacy":
        integrations.legacyPrompts = { count: 0, targets: [] };
        return reply({ cleaned: 1 });
      case "/api/integrations-clear-grants":
        return reply({ cleared: 1 });
      case "/api/execute":
        return reply({ status: "applied", requestId: "req-1", envelope: { ok: true, data: { total_queries: 42, hit_queries: 38, hit_rate: 0.905, rows: [] } } });
      default:
        return reply([]);
    }
  });
  await new Promise((ok, fail) => { server.once("error", fail); server.listen(0, "127.0.0.1", ok); });
  return {
    url: `http://127.0.0.1:${server.address().port}/`, calls,
    close: () => new Promise((ok) => { for (const r of streams) r.end(); server.close(ok); server.closeAllConnections(); }),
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

test("Developer & Agent Integrations toggles asynchronously via SSE and translates en/zh", async (t) => {
  const fixture = await startFixture();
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
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (v) => { window.__copied.push(v); } }, configurable: true });
  });
  page.on("pageerror", (e) => errors.push(e.stack || e.message));
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });

  await page.goto(`${fixture.url}#injection`);
  await page.locator("[data-dev-integrations]").waitFor();
  await page.locator("[data-cleanup-legacy]").waitFor();
  assert.match(await page.locator("#view h1").innerText(), /Developer & Agent Integrations/);

  // Toggle codex asynchronously (202 Accepted): show inline progress bar, no noisy start toast, notify on finish.
  await page.locator('[data-agent-toggle="codex"]').click({ force: true });
  await page.locator('[data-row="codex"] .ag-prog').waitFor();
  assert.equal(await page.locator("#notice").isHidden(), true, "must not spam start toast on toggle");
  await page.waitForFunction(() => document.querySelector('[data-row="codex"] small')?.textContent.includes("Connected"));
  assert.ok(fixture.calls.some((c) => c.path === "/api/integrations-toggle" && c.body.id === "codex"));
  await page.waitForFunction(() => !document.querySelector("#notice")?.hidden && document.querySelector("#notice")?.textContent.includes("codex"));

  // Copy MCP config & clean up legacy prompt block.
  await page.locator("[data-copy-mcp]").click();
  await page.waitForFunction(() => window.__copied.length === 1);
  assert.match(await page.evaluate(() => window.__copied[0]), /mcpServers/);
  await page.locator("[data-cleanup-legacy]").click();
  await page.locator("[data-legacy-banner]").waitFor({ state: "hidden" });

  const shotDir = process.env.RESPIRE_VNEXT_SCREENSHOT_DIR;
  if (shotDir) {
    await mkdir(shotDir, { recursive: true });
    await page.screenshot({ path: join(shotDir, "vnext-integrations-en.png") });
  }

  // Switch to zh and capture Chinese screenshots (including progress bar + completion toast and error toast).
  await page.locator("#language-dropdown .dropdown-toggle").click();
  await Promise.all([
    page.waitForNavigation(),
    page.locator('#language-dropdown [data-value="zh"]').click(),
  ]);
  await page.locator("[data-dev-integrations]").waitFor();
  await page.waitForFunction(() => document.querySelector("#view h1")?.innerText.includes("\u5f00\u53d1\u8005\u4e0e Agent \u96c6\u6210"));
  if (shotDir) {
    await page.screenshot({ path: join(shotDir, "vnext-integrations-zh.png") });
    await page.evaluate(async () => {
      const ev = new CustomEvent("respire-integrations", {
        detail: {
          cli: { enabled: true, installed: true, version: "2.0.2", busy: false },
          mcp: { enabled: true, endpoint: "http://127.0.0.1:15169/mcp", configJson: "{}", busy: false },
          activity: { enabled: true },
          legacyPrompts: { count: 0, targets: [] },
          targets: [
            { id: "codex", name: "codex", capability: "plugin", detected: true, enabled: true, busy: true, progress: 62, jobMessage: "Installing plugin via Agent CLI..." },
            { id: "claude", name: "claude code", capability: "mcp", detected: true, enabled: true, busy: false, detail: "~/.claude.json" },
            { id: "dsh", name: "dsh", capability: "plugin", detected: true, enabled: false, busy: false, auto: true },
          ],
        },
      });
      document.dispatchEvent(ev);
      (await import("/ui/core.js")).notify("claude code \u00b7 MCP \u5df2\u8fde\u63a5", false, 0);
    });
    await page.locator('[data-row="codex"] .ag-prog').waitFor();
    await page.screenshot({ path: join(shotDir, "toast-and-progress-zh.png") });
    await page.evaluate(async () => {
      (await import("/ui/core.js")).notify("codex: \u672a\u627e\u5230 codex CLI", true);
    });
    await page.locator("#notice.error").waitFor();
    await page.screenshot({ path: join(shotDir, "toast-error-zh.png") });
    await page.locator('nav [data-page="overview"]').click();
    await page.locator(".metric").first().waitFor();
    await page.screenshot({ path: join(shotDir, "vnext-overview-zh.png") });
  }
});

test("Agent Integrations completes via polling when /api/ui-stream returns 501 (Wails v3 buffered AssetServer)", async (t) => {
  const fixture = await startFixture({ streamStatus: 501, holdToggleMs: 250 });
  const context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  t.after(async () => {
    try { await context.close(); } finally { await fixture.close(); }
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  await page.goto(`${fixture.url}#injection`);
  await page.locator('[data-agent-toggle="codex"]').waitFor();
  await page.locator('[data-agent-toggle="codex"]').click({ force: true });
  await page.locator('[data-row="codex"] .ag-prog').waitFor();
  await page.waitForFunction(() => document.querySelector('[data-row="codex"] small')?.textContent.includes("Connected"));
  await page.waitForFunction(() => !document.querySelector("#notice")?.hidden && document.querySelector("#notice")?.textContent.includes("Plugin connected"));
});
