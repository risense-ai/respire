import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

const frontend = fileURLToPath(new URL("../internal/desktop/frontend", import.meta.url));
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
};

async function startFeedbackFixture() {
  const preferences = { onboardingCompleted: true, language: "en", modelMirror: "auto", proxyMode: "direct" };
  const calls = [];
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/api/ui-stream") {
      res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store", Connection: "keep-alive" });
      res.write(": keepalive\n\n");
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
    if (url.pathname === "/api/fail-416") {
      res.writeHead(416, { "Content-Type": "text/plain" }).end("Range Not Satisfiable");
      return;
    }
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
    calls.push({ path: url.pathname, body });
    const reply = (result) =>
      res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify({ ok: true, result }));
    switch (url.pathname) {
      case "/api/state":
        return reply({
          connected: true,
          preferences,
          lan: { lanEnabled: false, lanConfigured: false, lanTokenSource: "none", runtimeRunning: true },
          proxy: { mode: "direct", source: "off" },
          root: "C:/fixture/root",
          endpoint: "http://127.0.0.1:4091",
          version: "2.0.1-test",
          platform: "windows/amd64",
          health: { status: "ok", runtime_version: "2.0.3", capabilities: ["openapi.v1"] },
          task: { busy: false },
        });
      case "/api/preferences":
        Object.assign(preferences, body);
        return reply(preferences);
      case "/api/feedback-context":
        return reply({
          agents: [
            { id: "claude", name: "Claude Code", available: true },
            { id: "codex", name: "Codex", available: true },
            { id: "pi", name: "Pi Agent", available: false },
          ],
          ghAvailable: true,
          repoUrl: "https://github.com/risense-ai/respire",
          diagnostics: {
            clientVersion: "2.0.1-test",
            platform: "windows/amd64",
            connected: true,
            managed: true,
            runtimeVersion: "2.0.3",
            capabilities: ["openapi.v1"],
            engine: "cpu",
            proxyMode: "direct",
            lanEnabled: false,
          },
        });
      case "/api/feedback-prompt": {
        const starLine = body.allowStar
          ? "gh api -X PUT /user/starred/risense-ai/respire"
          : "Do NOT star the repository.";
        const diagBlock = body.includeDiagnostics
          ? "## Sanitized Client Diagnostics Snapshot\n{\"runtimeVersion\": \"2.0.3\"}\n"
          : "";
        return reply({
          prompt: [
            `# Task: Diagnose Respire Client Issue and Submit to GitHub`,
            `- **Issue Type**: ${body.issueType}`,
            body.description || "(No description provided)",
            diagBlock,
            "Never read or leak sensitive data",
            starLine,
          ].join("\n"),
        });
      }
      case "/api/feedback-launch":
        return reply({
          launched: true,
          agentId: body.agentId,
          agentName: body.agentId === "codex" ? "Codex" : "Claude Code",
          promptPath: "C:/temp/respire-issue-prompt.md",
          prompt: "stub",
        });
      case "/api/feedback-open-github":
        return reply({ url: "https://github.com/risense-ai/respire/issues/new?template=bug_report.yml" });
      case "/api/operations":
        return reply([]);
      case "/api/integrations-state": return reply({ targets: [], genericPrompt: "Configure Respire using rsrs mcp." });
      default:
        return reply({});
    }
  });
  await new Promise((ok, fail) => {
    server.once("error", fail);
    server.listen(0, "127.0.0.1", ok);
  });
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    calls,
    close: () =>
      new Promise((ok) => {
        server.close(ok);
        server.closeAllConnections();
      }),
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

test("Quick feedback modal copies prompt, launches AI assistant, opens GitHub, and translates en/zh", async (t) => {
  const fixture = await startFeedbackFixture();
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1180, height: 800 } });
  t.after(async () => {
    try {
      await context.close();
    } finally {
      await fixture.close();
    }
    assert.deepEqual(errors, []);
  });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  await page.addInitScript(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (v) => {
          window.__copied.push(v);
        },
      },
      configurable: true,
    });
  });
  page.on("pageerror", (err) => errors.push(err.stack || err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error" && !msg.text().includes("416 (Range Not Satisfiable)")) errors.push(msg.text());
  });

  await page.goto(`${fixture.url}#overview`);
  await page.locator("#feedback-entry").click();
  const dialog = page.locator("dialog.feedback-dialog[open]");
  await dialog.waitFor();
  await page.waitForFunction(() => document.querySelector("[data-fb-gh]")?.dataset.available === "true");

  assert.match(await dialog.locator("h2").innerText(), /Report Issue \/ Feedback/);
  assert.match(await dialog.locator("[data-fb-gh]").innerText(), /GitHub CLI \(gh\) detected/);

  // Inspect sanitized diagnostics preview.
  await dialog.locator(".feedback-preview summary").click();
  assert.match(await dialog.locator("[data-fb-diag-json]").innerText(), /"runtimeVersion": "2\.0\.3"/);

  // Star checkbox is strictly opt-in (unchecked by default).
  assert.equal(await dialog.locator("[data-fb-star]").isChecked(), false);
  await dialog.locator("[data-fb-desc]").fill("Model switch hangs during verify");
  await dialog.locator("[data-fb-copy]").click();
  await page.waitForFunction(() => window.__copied.length === 1);
  const firstPrompt = await page.evaluate(() => window.__copied.at(-1));
  assert.match(firstPrompt, /Issue Type\*\*: bug/);
  assert.match(firstPrompt, /Never read or leak sensitive data/);
  assert.match(firstPrompt, /Do NOT star the repository/);

  await dialog.locator('[data-fb-type="feature"]').click();
  await dialog.locator("[data-fb-star]").check();
  await dialog.locator("[data-fb-copy]").click();
  await page.waitForFunction(() => window.__copied.length === 2);
  const secondPrompt = await page.evaluate(() => window.__copied.at(-1));
  assert.match(secondPrompt, /Issue Type\*\*: feature/);
  assert.match(secondPrompt, /gh api -X PUT \/user\/starred\/risense-ai\/respire/);

  // Switch back to bug with star opted in, launch Codex, and test Open on GitHub.
  await dialog.locator('[data-fb-type="bug"]').click();
  await dialog.locator("[data-fb-agent]").selectOption("codex");
  await dialog.locator("[data-fb-launch]").click();
  await page.waitForFunction(() => document.querySelector("[data-fb-status]")?.innerText.includes("Codex"));
  const launchCall = fixture.calls.find((c) => c.path === "/api/feedback-launch");
  assert.equal(launchCall.body.agentId, "codex");
  assert.equal(launchCall.body.issueType, "bug");
  assert.equal(launchCall.body.allowStar, true);

  await dialog.locator("[data-fb-open-gh]").click();
  await page.waitForFunction(() => document.querySelector("[data-fb-status]")?.innerText.includes("GitHub issue page"));
  const openCall = fixture.calls.find((c) => c.path === "/api/feedback-open-github");
  assert.equal(openCall.body.issueType, "bug");

  const shotDir = process.env.RESPIRE_FEEDBACK_SCREENSHOT_DIR;
  if (shotDir) {
    await mkdir(shotDir, { recursive: true });
    await dialog.screenshot({ path: join(shotDir, "feedback-en.png") });
  }

  // Close, switch language to zh, reopen and verify translated labels.
  await dialog.locator("[data-fb-close]").first().click();
  await page.goto(`${fixture.url}#settings`);
  await page.locator('[data-pref-group="language"] [data-pref-opt="zh"]').waitFor();
  await Promise.all([
    page.waitForNavigation(),
    page.locator('[data-pref-group="language"] [data-pref-opt="zh"]').click(),
  ]);
  await page.locator("#feedback-entry").click();
  const zhDialog = page.locator("dialog.feedback-dialog[open]");
  await zhDialog.waitFor();
  await page.waitForFunction(() => document.querySelector("[data-fb-gh]")?.dataset.available === "true");
  assert.match(await zhDialog.locator("h2").innerText(), /\u5feb\u901f\u53cd\u9988/);
  assert.match(await zhDialog.locator("[data-fb-launch]").innerText(), /\u542f\u52a8 AI \u8bca\u65ad\u5e76\u63d0 Issue/);

  if (shotDir) {
    await zhDialog.screenshot({ path: join(shotDir, "feedback-zh.png") });
  }
  await zhDialog.locator("[data-fb-close]").first().click();

  // Verify automatic capture of non-JSON HTTP 416 and uncaught JS errors, plus toast Report button.
  await page.evaluate(async () => {
    const { api } = await import("/ui/core.js");
    try { await api("fail-416"); } catch {}
    window.dispatchEvent(new ErrorEvent("error", { message: "Simulated ReferenceError" }));
  });
  const toastReport = page.locator("#notice.error [data-notice-report]");
  await toastReport.waitFor({ state: "visible" });
  await toastReport.click();
  const errDialog = page.locator("dialog.feedback-dialog[open]");
  await errDialog.waitFor();
  assert.match(await errDialog.locator("[data-fb-desc]").inputValue(), /Simulated ReferenceError/);
  await errDialog.locator("[data-fb-copy]").click();
  await page.waitForFunction(() => window.__copied.length === 1);
  const promptCall = fixture.calls.filter((c) => c.path === "/api/feedback-prompt").at(-1);
  assert.ok(Array.isArray(promptCall.body.clientErrors), "expected clientErrors attached to prompt request");
  assert.ok(promptCall.body.clientErrors.some((e) => e.status === 416 && e.path === "/api/fail-416"));
  assert.ok(promptCall.body.clientErrors.some((e) => e.kind === "js" && e.message.includes("Simulated ReferenceError")));
});
