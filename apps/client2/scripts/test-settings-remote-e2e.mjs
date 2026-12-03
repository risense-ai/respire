import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const frontend = fileURLToPath(new URL("../internal/desktop/frontend", import.meta.url));
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };
const TOKEN = "rsrs_lan_remote_fixture_0123456789abcdef";

async function startRemoteFixture() {
  const preferences = { onboardingCompleted: true, language: "en", modelMirror: "auto", proxyMode: "direct" };
  const remote = { mode: "local", remoteUrl: "", tokenConfigured: false, connected: false, lastError: "" };
  const lan = { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true, restarted: false };
  const calls = [];
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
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
          connected: remote.mode === "remote" ? remote.connected : true,
          preferences, remote, lan, proxy: { mode: "direct", source: "off" },
          root: "C:/fixture/root",
          endpoint: remote.mode === "remote" ? remote.remoteUrl : "http://127.0.0.1:15169",
          version: "2.0.0-test", platform: "windows/amd64",
          status: { status: "ok", summary: { data_dir: "C:/fixture/data" } },
          health: { status: "ok", instance_id: "fixture", generation: 1, capabilities: ["openapi.v1"] },
          task: { busy: false },
        });
      case "/api/preferences":
        Object.assign(preferences, body);
        return reply(preferences);
      case "/api/remote-config":
        remote.mode = body.mode === "remote" ? "remote" : "local";
        if (body.remoteUrl !== undefined) remote.remoteUrl = body.remoteUrl;
        if (body.token) remote.tokenConfigured = true;
        if (remote.mode === "remote") {
          if (body.token === "wrong-token") {
            remote.connected = false;
            remote.lastError = "Remote Runtime rejected the LAN token (401)";
          } else {
            remote.connected = remote.tokenConfigured;
            remote.lastError = remote.connected ? "" : "Remote LAN token is not configured for this endpoint";
          }
        } else {
          remote.connected = false;
          remote.lastError = "";
        }
        return reply({ ...remote });
      case "/api/remote-token-clear":
        remote.tokenConfigured = false;
        remote.connected = false;
        remote.lastError = "Remote LAN token is not configured for this endpoint";
        return reply({ cleared: true });
      case "/api/operations":
      case "/api/inject-targets":
      case "/api/plugins":
        return reply([]);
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

test("Remote Runtime mode connects via URL+token, disables local controls, handles 401/clear, and translates", async (t) => {
  const fixture = await startRemoteFixture();
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  t.after(async () => {
    try { await context.close(); } finally { await fixture.close(); }
    assert.deepEqual(errors, []);
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  page.on("pageerror", (err) => errors.push(err.stack || err.message));
  page.on("console", (msg) => { if (msg.type() === "error") errors.push(msg.text()); });

  await page.goto(`${fixture.url}#settings`);
  const panel = page.locator("[data-remote-panel]");
  await panel.waitFor();
  await panel.scrollIntoViewIfNeeded();

  assert.equal(await page.locator('[data-remote-mode-opt="local"]').getAttribute("aria-checked"), "true");
  assert.equal(await page.locator("[data-lan-toggle]").isDisabled(), false);

  await page.locator('[data-remote-mode-opt="remote"]').click();
  await page.locator("[data-remote-url]").fill("http://192.168.1.10:15169");
  await page.locator("[data-remote-token]").fill(TOKEN);
  await page.locator("[data-remote-save]").click();

  await page.waitForFunction(() => document.querySelector("[data-remote-status]")?.innerText.includes("Connected"));
  assert.equal(await page.locator("[data-remote-token]").inputValue(), "");
  assert.equal(await page.locator("[data-lan-toggle]").isDisabled(), true);
  assert.equal(await page.locator("[data-lan-token-reset]").isDisabled(), true);
  assert.equal(await page.locator("[data-remote-host-notice]").isVisible(), true);

  const leaked = await page.evaluate((tok) =>
    Object.values(localStorage).some((v) => v.includes(tok)) ||
    Object.values(sessionStorage).some((v) => v.includes(tok)), TOKEN);
  assert.equal(leaked, false);

  const shotDir = process.env.RESPIRE_REMOTE_SCREENSHOT_DIR;
  if (shotDir) await panel.screenshot({ path: join(shotDir, "remote-settings-en.png") });

  await page.locator('[data-pref-group="language"] [data-pref-opt="zh"]').click();
  await page.waitForFunction(() => document.querySelector("[data-remote-panel] h2")?.textContent.includes("\u8fdc\u7a0b Runtime"));
  if (shotDir) await panel.screenshot({ path: join(shotDir, "remote-settings-zh.png") });

  await page.locator('[data-pref-group="language"] [data-pref-opt="en"]').click();
  await page.waitForFunction(() => document.querySelector("[data-remote-panel] h2")?.textContent.includes("Remote Runtime"));

  await page.locator("[data-remote-token]").fill("wrong-token");
  await page.locator("[data-remote-save]").click();
  await page.waitForFunction(() => document.querySelector("[data-remote-status]")?.innerText.includes("401"));
  assert.equal((await page.locator("[data-remote-status]").innerText()).includes("wrong-token"), false);

  await page.locator("[data-remote-url]").fill("http://192.168.1.99:15169");
  await page.locator("[data-remote-token]").focus();
  await page.evaluate(() => document.querySelector("header button")?.click());
  assert.equal(await page.locator("[data-remote-url]").inputValue(), "http://192.168.1.99:15169");

  await page.locator("[data-remote-token-clear]").click();
  await page.locator('dialog[open] button[type="submit"]').click();
  await page.waitForFunction(() => document.querySelector("[data-remote-status]")?.innerText.includes("Not configured"));
  assert.equal(await page.locator("[data-remote-token-clear]").isDisabled(), true);
  assert.ok(fixture.calls.some((c) => c.path === "/api/remote-token-clear" && c.body.remoteUrl === "http://192.168.1.10:15169"));

  await page.locator('[data-remote-mode-opt="local"]').click();
  await page.waitForFunction(() => document.querySelector("[data-remote-status]")?.innerText.includes("Local Runtime"));
  assert.equal(await page.locator('[data-remote-mode-opt="local"]').getAttribute("aria-checked"), "true");
  assert.equal(await page.locator("[data-remote-form]").isVisible(), false);
  assert.equal(await page.locator("[data-lan-toggle]").isDisabled(), false);
  assert.ok(fixture.calls.some((c) => c.path === "/api/remote-config" && c.body.mode === "remote" && c.body.remoteUrl === "http://192.168.1.10:15169"));
});
