import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const frontend = fileURLToPath(new URL("../internal/desktop/frontend", import.meta.url));
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };
const contentSecurityPolicy = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

async function startTelemetryFixture() {
  // Omit telemetryEnabled to exercise the frontend's default for existing profiles.
  const preferences = { onboardingCompleted: true, language: "en", modelMirror: "auto", proxyMode: "direct" };
  const calls = [];
  const errors = [];
  const beacons = new EventEmitter();
  const preview = () => ({
    enabled: preferences.telemetryEnabled !== false,
    endpoint: "https://telemetry.example.invalid/events",
    payload: preferences.telemetryEnabled === false ? null : {
      schemaVersion: 1,
      telemetryId: "7cc4a44b-0254-4bd1-a773-4daef73e5a64",
      clientVersion: "2.0.1-test", os: "windows", arch: "amd64",
      buckets: [{
        day: "2026-12-25",
        views: { settings: { opens: 1, validVisits: 1, dwellSec: 12 } },
        actions: { "feedback.open.manual": 1 },
      }],
    },
  });
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://127.0.0.1");
      if (url.pathname === "/api/ui-stream") {
        res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store", Connection: "keep-alive" });
        res.write(": keepalive\n\n");
        req.on("close", () => res.end());
        return;
      }
      if (!url.pathname.startsWith("/api/")) {
        if (url.pathname === "/wails/runtime.js") return res.writeHead(200, { "Content-Type": "text/javascript" }).end();
        if (url.pathname === "/favicon.ico") return res.writeHead(204).end();
        const rel = url.pathname === "/" ? "workspace.html" : decodeURIComponent(url.pathname.slice(1));
        const target = resolve(frontend, rel);
        if (!target.startsWith(frontend + sep)) return res.writeHead(404).end();
        const data = await readFile(target);
        if (extname(target) === ".html") res.setHeader("Content-Security-Policy", contentSecurityPolicy);
        return res.writeHead(200, { "Content-Type": types[extname(target)] || "application/octet-stream" }).end(data);
      }
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
      calls.push({ method: req.method, path: url.pathname, body });
      const json = result => res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(result));
      const reply = result => json({ ok: true, result });
      switch (url.pathname) {
        case "/api/state":
          return reply({
            connected: true, preferences,
            lan: { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true },
            proxy: { mode: "direct", source: "off" },
            root: "C:/fixture/root", endpoint: "http://127.0.0.1:4091",
            version: "2.0.1-test", platform: "windows/amd64",
            status: { status: "ok", summary: { data_dir: "C:/fixture/data" } },
            health: { status: "ok", instance_id: "fixture", generation: 1, capabilities: ["openapi.v1"] },
            task: { busy: false },
          });
        case "/api/preferences":
          Object.assign(preferences, body);
          return reply(preferences);
        case "/api/telemetry-preview":
          // This bridge endpoint intentionally returns raw JSON, without an API envelope.
          return json(preview());
        case "/api/telemetry-event":
          beacons.emit(`${body.name}:${body.open}`, body);
          return reply({});
        case "/api/operations":
          return reply([]);
        case "/api/integrations-state": return reply({ targets: [], genericPrompt: "Configure Respire using rsrs mcp." });
        case "/api/host-config":
          return reply({ diary_mode: "manual" });
        case "/api/execute":
          return reply({
            id: body.id, name: body.name, state: "done",
            envelope: { summary: { workspace_mode: "normal", diary_mode: "concise" } },
          });
        default:
          return reply({});
      }
    } catch (error) {
      errors.push(String(error));
      res.writeHead(500).end();
    }
  });
  await new Promise((ok, fail) => { server.once("error", fail); server.listen(0, "127.0.0.1", ok); });
  return {
    url: `http://127.0.0.1:${server.address().port}/`, calls, errors,
    waitForView: (name, open) => once(beacons, `${name}:${open}`, { signal: AbortSignal.timeout(7000) }).then(([body]) => body),
    close: () => new Promise(ok => { server.close(ok); server.closeAllConnections(); }),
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

function eventResponse(page, name, open) {
  return page.waitForResponse(response => {
    if (new URL(response.url()).pathname !== "/api/telemetry-event") return false;
    const request = response.request();
    const body = request.postDataJSON();
    return request.method() === "POST" && body.kind === "view" && body.name === name && body.open === open;
  });
}

for (const language of ["en", "zh"]) {
  test(`telemetry view beacons, default opt-in, JSON preview, and opt-out (${language})`, async t => {
    const fixture = await startTelemetryFixture();
    let context;
    const errors = [];
    t.after(async () => {
      try { await context?.close(); } finally { await fixture.close(); }
      assert.deepEqual([...errors, ...fixture.errors], []);
    });
    context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
    // Refuse public requests even if the UI accidentally tries to submit the preview.
    const fixtureOrigin = new URL(fixture.url).origin;
    context.on("request", request => {
      if (new URL(request.url()).origin !== fixtureOrigin) {
        errors.push(`Unexpected external request: ${request.url()}`);
      }
    });
    const page = await context.newPage();
    page.setDefaultTimeout(7000);
    page.on("pageerror", error => errors.push(error.stack || error.message));
    page.on("console", message => { if (message.type() === "error") errors.push(message.text()); });

    const entered = eventResponse(page, "settings", true);
    const documentResponse = await page.goto(`${fixture.url}#settings`);
    assert.equal(documentResponse.headers()["content-security-policy"], contentSecurityPolicy);
    assert.equal((await entered).ok(), true);
    const toggle = page.locator('[data-pref="telemetryEnabled"]');
    await toggle.waitFor();
    assert.equal(await toggle.isChecked(), true);

    if (language === "zh") {
      await Promise.all([
        page.waitForNavigation(),
        page.locator('[data-pref-group="language"] [data-pref-opt="zh"]').click(),
      ]);
      await toggle.waitFor();
      assert.equal(await toggle.isChecked(), true);
    }
    const panel = page.locator("section").filter({ has: page.locator('[data-pref="telemetryEnabled"]') }).last();
    const preview = page.locator("[data-telemetry-preview]");
    assert.equal(await panel.locator("h2").innerText(), language === "en" ? "Usage Telemetry" : "\u4f7f\u7528\u9065\u6d4b");
    assert.equal(await toggle.getAttribute("aria-label"), language === "en" ? "Share anonymous usage data" : "\u5206\u4eab\u533f\u540d\u4f7f\u7528\u6570\u636e");
    assert.match(await preview.innerText(), language === "en" ? /preview telemetry/i : /\u9884\u89c8/);
    assert.equal(await preview.isEnabled(), true);
    assert.equal(await page.locator("#notice.error:visible").count(), 0);
    const shotDir = process.env.RESPIRE_TELEMETRY_SCREENSHOT_DIR;
    if (shotDir) {
      await mkdir(shotDir, { recursive: true });
      await panel.screenshot({ path: join(shotDir, `telemetry-settings-${language}.png`) });
    }

    async function inspectPreview(enabled) {
      const [response] = await Promise.all([
        page.waitForResponse(response => new URL(response.url()).pathname === "/api/telemetry-preview"),
        preview.click(),
      ]);
      assert.equal(response.request().method(), "GET");
      assert.equal(response.ok(), true);
      const raw = await response.json();
      assert.equal(raw.enabled, enabled);
      assert.equal(typeof raw.endpoint, "string");
      const dialog = page.locator("dialog.telemetry-preview-dialog[open]");
      await dialog.waitFor();
      const payload = JSON.parse(await dialog.locator("pre").innerText());
      assert.deepEqual(payload, raw.payload);
      if (enabled) {
        assert.deepEqual(Object.keys(payload).sort(), ["arch", "buckets", "clientVersion", "os", "schemaVersion", "telemetryId"]);
        assert.equal(payload.schemaVersion, 1);
        assert.match(payload.telemetryId, /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
        assert.equal(payload.clientVersion, "2.0.1-test");
        assert.equal(payload.os, "windows");
        assert.equal(payload.arch, "amd64");
        assert.deepEqual(payload.buckets, [{
          day: "2026-12-25",
          views: { settings: { opens: 1, validVisits: 1, dwellSec: 12 } },
          actions: { "feedback.open.manual": 1 },
        }]);
      } else assert.equal(payload, null);
      assert.ok((await dialog.innerText()).includes(raw.endpoint));
      // Check before screenshots can scroll elements into view and conceal clipping.
      const geometry = await dialog.locator("h2").evaluate(title => {
        const rect = title.getBoundingClientRect();
        const modal = title.closest("dialog").getBoundingClientRect();
        return {
          title: { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom, width: rect.width, height: rect.height },
          dialog: { left: modal.left, top: modal.top, right: modal.right, bottom: modal.bottom },
          width: innerWidth, height: innerHeight,
        };
      });
      assert.deepEqual({ width: geometry.width, height: geometry.height }, { width: 1180, height: 800 });
      assert.ok(geometry.title.width > 0 && geometry.title.height > 0, "Preview title must have a visible area");
      for (const [part, rect] of Object.entries({ title: geometry.title, dialog: geometry.dialog })) {
        assert.ok(rect.left >= 0 && rect.top >= 0 && rect.right <= geometry.width && rect.bottom <= geometry.height,
          `Preview ${part} must fit the viewport (${language}, enabled=${enabled}): ${JSON.stringify(geometry)}`);
      }
      if (shotDir) await dialog.screenshot({ path: join(shotDir, `telemetry-preview-${enabled ? "enabled" : "disabled"}-${language}.png`) });
      assert.match(await dialog.locator("h2").innerText(), language === "en" ? /telemetry preview/i : /\u9884\u89c8/);
      const status = await dialog.locator(".dialog-body p").first().innerText();
      if (language === "en") assert.match(status, enabled ? /Enabled:\s*Yes/ : /Enabled:\s*No/);
      else {
        assert.match(status, /\p{Script=Han}/u);
        assert.doesNotMatch(status, /\b(?:Enabled|Yes|No)\b/);
      }
      await dialog.getByRole("button", { name: language === "en" ? "Close" : "\u5173\u95ed", exact: true }).click();
      await dialog.waitFor({ state: "hidden" });
    }
    await inspectPreview(true);

    const exited = eventResponse(page, "settings", false);
    await page.locator('nav [data-page="overview"]').click();
    const dwell = (await exited).request().postDataJSON().dwellSec;
    assert.equal(typeof dwell, "number");
    assert.ok(Number.isFinite(dwell) && dwell >= 0);
    const returned = eventResponse(page, "settings", true);
    await page.locator('nav [data-page="settings"]').click();
    await returned;
    await toggle.waitFor();

    const [saved] = await Promise.all([
      page.waitForResponse(response => new URL(response.url()).pathname === "/api/preferences" && response.request().postDataJSON()?.telemetryEnabled === false),
      toggle.uncheck(),
    ]);
    assert.equal(saved.request().method(), "POST");
    assert.equal(saved.ok(), true);
    assert.deepEqual(saved.request().postDataJSON(), { telemetryEnabled: false });
    assert.equal(await toggle.isChecked(), false);
    await inspectPreview(false);

    await page.reload();
    await toggle.waitFor();
    assert.equal(await toggle.isChecked(), false);
    const beforeNavigation = fixture.calls.filter(call => call.path === "/api/telemetry-event").length;
    await page.locator('nav [data-page="overview"]').click();
    await page.locator('[data-page="overview"].view-page').waitFor();
    await page.locator('nav [data-page="settings"]').click();
    await toggle.waitFor();
    await inspectPreview(false);
    assert.equal(fixture.calls.filter(call => call.path === "/api/telemetry-event").length, beforeNavigation);
  });
}

test("wizard and quickpanel emit view entry and exit beacons", async t => {
  const fixture = await startTelemetryFixture();
  let context;
  const errors = [];
  t.after(async () => {
    try { await context?.close(); } finally { await fixture.close(); }
    assert.deepEqual([...errors, ...fixture.errors], []);
  });
  context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  const fixtureOrigin = new URL(fixture.url).origin;
  context.on("request", request => {
    if (new URL(request.url()).origin !== fixtureOrigin) {
      errors.push(`Unexpected external request: ${request.url()}`);
    }
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  page.on("pageerror", error => errors.push(error.stack || error.message));
  page.on("console", message => { if (message.type() === "error") errors.push(message.text()); });
  await page.goto(`${fixture.url}#settings`);
  const wizardEntry = eventResponse(page, "wizard", true);
  await page.locator("[data-wizard-reopen]").click();
  assert.equal((await wizardEntry).ok(), true);
  await page.locator("#onboarding").waitFor({ state: "visible" });
  const wizardExit = eventResponse(page, "wizard", false);
  await page.locator("[data-wizard-exit]").click();
  assert.equal((await wizardExit).ok(), true);
  await page.locator("#onboarding").waitFor({ state: "hidden" });

  const quickpanelEntry = eventResponse(page, "quickpanel", true);
  await page.goto(`${fixture.url}quickpanel.html`);
  assert.equal((await quickpanelEntry).ok(), true);
  await page.locator("#qp-body .qp-metrics").waitFor();
  // Unload keepalive requests may outlive the browser's response event owner.
  const quickpanelExit = fixture.waitForView("quickpanel", false);
  await page.evaluate(url => location.assign(url), `${fixture.url}#settings`);
  assert.equal((await quickpanelExit).kind, "view");
  await page.locator('[data-page="settings"].view-page').waitFor();
  for (const name of ["wizard", "quickpanel"]) {
    const body = fixture.calls.find(call => call.path === "/api/telemetry-event" && call.body.name === name && call.body.open === false).body;
    assert.equal(body.kind, "view");
    assert.ok(Number.isFinite(body.dwellSec) && body.dwellSec >= 0);
  }
});
