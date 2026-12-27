import assert from "node:assert/strict";
import { existsSync, mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { after, before, test } from "node:test";
import { granite, startModelsFixture } from "./models-e2e-fixture.mjs";

const require = createRequire(import.meta.url);
export function resolvePlaywright(override = process.env.PLAYWRIGHT_CORE_PATH) {
  return require.resolve(override ? resolve(override) : "playwright-core");
}
export function loadPlaywright(override) {
  return require(resolvePlaywright(override));
}
export function findChromium(chromium, override = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH) {
  if (override) {
    if (!existsSync(override)) throw new Error(`Chromium executable does not exist: ${override}`);
    return resolve(override);
  }
  return [
    "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    ...[process.env.ProgramFiles, process.env.LOCALAPPDATA].filter(Boolean).flatMap(root => [
      join(root, "Microsoft/Edge/Application/msedge.exe"), join(root, "Google/Chrome/Application/chrome.exe"),
    ]),
    ...["/Applications", join(homedir(), "Applications")].flatMap(root => [
      join(root, "Google Chrome.app/Contents/MacOS/Google Chrome"),
      join(root, "Chromium.app/Contents/MacOS/Chromium"),
      join(root, "Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
    ]),
    chromium.executablePath(),
  ].find(existsSync);
}

const large = "granite-311m-r2";
const taskProgress = "[data-model-task-progress]";
const reopen = '[data-model="reopen-download"]';
const downloadDialog = 'dialog:has([data-dl="background"])';
let browser;

async function openModels(t, options) {
  const fixture = await startModelsFixture(options);
  let context;
  const errors = [];
  t.after(async () => {
    try { await context?.close(); } finally { await fixture.close(); }
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });
  context = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
  const page = await context.newPage();
  page.setDefaultTimeout(7000);
  await page.addInitScript(() => {
    window.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async value => { window.__copied.push(value); } },
      configurable: true,
    });
  });
  page.on("pageerror", error => errors.push(error.stack || error.message));
  page.on("console", message => {
    if (message.type() === "error") errors.push(message.text());
  });
  await page.goto(`${fixture.url}#models`);
  await page.locator('[data-catalog-model="granite-311m-r2"]').waitFor();
  await page.locator('[data-model-dock] [data-catalog-action]').first().waitFor();
  return { page, fixture };
}

async function text(page, selector, value, timeout = 7000) {
  await page.waitForFunction(({ selector, value }) => document.querySelector(selector)?.textContent.includes(value),
    { selector, value }, { timeout });
}
async function confirm(page) {
  await page.locator('dialog[open] button[type="submit"]').click();
}
async function selectModel(page, model) {
  await page.locator(`[data-catalog-model="${model}"]`).click();
  await text(page, "[data-model-dock]", granite[model]?.name || "quantized");
}
async function startDownload(page, model, variant) {
  await selectModel(page, model);
  await text(page, "[data-model-dock]", variant);
  await page.locator('[data-catalog-action="download"]').click();
  await page.locator(`${downloadDialog}[open] [data-dl=background]`).waitFor();
}
async function background(page) {
  await page.locator(`${downloadDialog} [data-dl=background]`).click();
  await page.locator(downloadDialog).waitFor({ state: "hidden" });
  await page.locator(`${taskProgress} ${reopen}`).waitFor();
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  before(async () => {
    const { chromium } = loadPlaywright();
    const executablePath = findChromium(chromium);
    assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
    browser = await chromium.launch({ executablePath, headless: true });
  });
  after(() => browser?.close());

  test("pinned catalog and retired active selections render in both languages", async t => {
    const shots = resolve(process.env.RESPIRE_MODELS_SCREENSHOT_DIR || ".tmp/issue334/screenshots");
    mkdirSync(shots, { recursive: true });
    for (const language of ["en", "zh"]) {
      for (const [model, variant, legacy] of [
        [large, "quint8_avx2", false], ["m3", "quantized", false],
        ["granite-97m-r2", "quint8_avx2", true],
        ["bge-base-zh-v1.5", "quantized", true],
        ["bge-small-zh-v1.5", "quantized", true],
        [large, "standard", true], [large, "quantized", true], ["m3", "fp16", true],
        ["custom-serving-model", "custom", true], ["m3", null, true],
      ]) {
        const active = { model, variant, engine: "cpu" };
        const { page, fixture } = await openModels(t, { scenario: { active } });
        if (language === "zh") {
          await page.locator("#language-dropdown button").click();
          const reloaded = page.waitForEvent("load");
          await page.locator('#language-dropdown [data-value="zh"]').click();
          await reloaded;
          await page.waitForFunction(() => document.documentElement.lang === "zh-CN");
          await page.locator('[data-catalog-model="granite-311m-r2"]').waitFor();
          await page.locator('[data-model-dock] [data-catalog-action]').first().waitFor();
        }
        assert.deepEqual(await page.locator("[data-catalog-model]").evaluateAll(nodes =>
          nodes.map(node => node.dataset.catalogModel)), [large, "m3"]);
        assert.equal(await page.locator("[data-variants], [data-catalog-variant], [data-weights]").count(), 0);
        assert.equal(await page.locator("[data-legacy-model]").isVisible(), legacy);
        if (legacy) await text(page, "[data-legacy-model]", variant || model);
        assert.equal(await page.locator("[data-catalog-engine]").count(), 3);
        assert.deepEqual(fixture.selection, active);
        assert.deepEqual(fixture.switches, []);
        if (model === large) await page.screenshot({
          path: join(shots, "models-" + (legacy ? "legacy" : "pinned") + "-" + language + ".png"), fullPage: true,
        });
        await page.context().close();
        await fixture.close();
      }
    }
  });

  test("curated mirror header persists custom URL and notices clear", async t => {
    const { page } = await openModels(t);
    const select = page.locator("[data-mirror] [name=mirror]");
    const custom = page.locator("[name=mirror-custom]");
    const save = page.locator("[data-mirror] [type=submit]");
    const dismiss = page.locator("[data-notice-dismiss]");
    await select.selectOption("https://hf-mirror.com");
    await text(page, "#notice", "Download mirror saved");
    await page.reload();
    assert.equal(await select.inputValue(), "https://hf-mirror.com");
    await select.selectOption("custom");
    await custom.fill("https://mirror.example.org");
    await save.click();
    await text(page, "#notice", "Download mirror saved");
    await page.reload();
    assert.equal(await select.inputValue(), "custom");
    assert.equal(await custom.inputValue(), "https://mirror.example.org");
    await custom.fill("ftp://bad");
    await save.click();
    await text(page, "#notice.error", "Enter a valid HTTP or HTTPS mirror URL.");
    await dismiss.click();
    await page.locator("#notice").waitFor({ state: "hidden" });
    await select.selectOption("auto");
    await text(page, "#notice", "Download mirror saved");
  });

  test("2-model matrix keeps 0px vertical jump and dock supports two-step download, enable, probe, and delete", async t => {
    const { page, fixture } = await openModels(t);
    assert.equal(await page.locator("[data-catalog-model]").count(), 2);
    assert.equal(await page.locator("select[name=model], [data-mode-selector]").count(), 0);
    assert.equal(await page.locator('[data-catalog-model="bge-m3-distill-8l"]').count(), 0);

    await selectModel(page, large);
    assert.equal(await page.locator("[data-variants], [data-catalog-variant]").count(), 0);
    await selectModel(page, "m3");
    await selectModel(page, large);

    await page.locator("[data-catalog-engine=cpu]").waitFor();
    await page.locator("[data-catalog-engine=gpu]").waitFor();
    await page.locator("[data-catalog-engine=npu]").waitFor();

    await startDownload(page, large, "quint8_avx2");
    await background(page);
    await text(page, taskProgress, "40%");
    fixture.progressDownload(large, 100, "completed");
    await page.locator(`${taskProgress} ${reopen}`).waitFor({ state: "hidden" });
    assert.deepEqual(fixture.switches, []);
    await page.locator('[data-catalog-action="enable"]').waitFor();
    await page.locator('[data-catalog-action="probe"]').waitFor();
    await page.locator('[data-catalog-action="delete"]').waitFor();

    await page.locator("[data-catalog-engine=npu]").click();
    await page.locator('[data-catalog-action="probe"]').click();
    const modal = page.locator("dialog.model-probe-dialog[open]");
    await modal.waitFor();
    await page.locator('[data-probe-status][data-result="pass"]').waitFor();
    await text(page, "[data-probe-status]", "Pass");
    assert.equal(fixture.selection.model, "m3");
    await modal.locator("[data-probe-copy]").click();
    const issueHref = await modal.locator("[data-probe-issue]").getAttribute("href");
    assert.ok(issueHref.startsWith("https://github.com/risense-ai/respire/issues/new?"));
    assert.equal(await page.evaluate(() => window.__copied.length), 1);

    fixture.setProbeFailure(true);
    await modal.locator("[data-probe-retry]").click();
    await page.locator('[data-probe-status][data-result="fail"]').waitFor();
    await text(page, "[data-probe-status]", "Fail");
    await modal.locator("[data-probe-close]").click();

    await page.locator('[data-catalog-action="delete"]').click();
    await confirm(page);
    await page.locator('[data-catalog-action="download"]').waitFor();
    assert.equal(fixture.deletions.length, 1);

    await startDownload(page, large, "quint8_avx2");
    await text(page, `${downloadDialog} [data-dl-bytes]`, "40%");
    fixture.progressDownload(large, 100, "completed");
    await page.locator(`${downloadDialog} [data-dl=dismiss]`).click();
    await page.locator("[data-catalog-engine=npu]").click();
    assert.equal(await page.locator('[data-catalog-action="enable"]').isDisabled(), true);
    await page.locator('[data-catalog-action="probe"]').click();
    await modal.waitFor();
    await page.locator('[data-probe-status][data-result="fail"]').waitFor();
    await modal.locator("[data-probe-close]").click();
    assert.equal(await page.locator('[data-catalog-action="enable"]').isDisabled(), true);
    fixture.setProbeFailure(false);
    await page.locator('[data-catalog-action="probe"]').click();
    await modal.waitFor();
    await page.locator('[data-probe-status][data-result="pass"]').waitFor();
    await modal.locator("[data-probe-close]").click();
    assert.equal(await page.locator('[data-catalog-action="enable"]').isDisabled(), false);
    await page.locator("[data-catalog-engine=gpu]").click();
    assert.equal(await page.locator('[data-catalog-action="enable"]').isDisabled(), true);
    await page.locator("[data-catalog-engine=npu]").click();
    await page.locator('[data-catalog-action="enable"]').click();
    await page.locator('[data-catalog-action="enabled"]:disabled').waitFor();
    await page.locator('[data-catalog-action="open"]').waitFor();
    assert.deepEqual(fixture.selection, { model: large, variant: "quint8_avx2", engine: "npu" });

    assert.equal(await page.locator("[data-live] details, [data-live] pre").count(), 0);
    await page.locator("[data-models-live-card] .model-latency-sparkline polyline").waitFor();
    await text(page, "[data-models-live-card]", "Granite 311M R2");
    await text(page, "[data-models-live-card]", "NPU");
    await text(page, "[data-models-live-card]", "4,242");
    const twinHeights = await page.evaluate(() => [
      document.querySelector("[data-models-live-card]").getBoundingClientRect().height,
      document.querySelector("[data-models-tasks-card]").getBoundingClientRect().height,
    ]);
    assert.equal(twinHeights[0], twinHeights[1]);

    const copiedBefore = await page.evaluate(() => window.__copied.length);
    await page.locator("[data-copy-snapshot]").click();
    await text(page, "#notice", "Snapshot copied");
    const copiedSnapshot = await page.evaluate((idx) => JSON.parse(window.__copied[idx]), copiedBefore);
    assert.ok("inference" in copiedSnapshot && "index" in copiedSnapshot && "model" in copiedSnapshot);

    await page.locator("nav [data-page=overview]").click();
    await page.waitForURL("**/#overview");
    await text(page, "[data-overview-metrics] .index-kpi", "Granite 311M R2 · quint8_avx2");
    await text(page, "[data-overview-metrics] .index-kpi", "1 / 20 (5%)");
    await text(page, "[data-overview-model-content]", "Granite 311M R2 · quint8_avx2");
    await text(page, "[data-overview-model-content]", "NPU");
    await text(page, "[data-overview-model-content]", "ms");
    await page.locator('[data-overview-details] [data-go="models"]').click();
    await page.waitForURL("**/#models");
  });

  test("reindex updates within five seconds, cancels after navigation, and onboarding defaults to granite-311m-r2", async t => {
    const { page, fixture } = await openModels(t);
    await page.locator("[data-model=rebuild]").click();
    await confirm(page);
    await page.locator(`${taskProgress} progress[value="1"][max="20"]`).waitFor();
    fixture.progressIndex(9);
    await text(page, "[data-inference-status]", "9 / 20", 4800);
    await page.locator("nav [data-page=overview]").click();
    await page.waitForURL("**/#overview");
    await page.locator("nav [data-page=models]").click();
    await page.waitForURL("**/#models");
    await page.locator('[data-live] [data-model="cancel"]').click();
    await text(page, "#notice.error", "Index rebuild cancelled");

    fixture.preferences.onboardingCompleted = false;
    fixture.preferences.onboardingStep = "model";
    await page.reload();
    await page.locator("[data-next-model]:enabled").waitFor();
    assert.equal(await page.locator(".wizard-customize").getAttribute("open"), null);
    assert.match(await page.locator("[data-setup-summary]").textContent(), /Granite.*CPU/s);
    await page.locator(".wizard-customize summary").click();
    await page.locator('[data-choice="granite-311m-r2"].active').waitFor();
    assert.equal(await page.locator("[data-weights]").count(), 0);
    await page.locator('.wizard-engines [data-choice="cpu"].active').waitFor();
    await page.locator("[data-next-model]").click();
    await page.locator(".wizard-stagelist").waitFor();
    assert.equal(fixture.preferences.onboardingStep, "execute");
  });

  test("1s live telemetry updates card and discards stale responses across scope change", async t => {
    let callCount = 0;
    let releaseDelayed;
    const delayedGate = new Promise(resolve => { releaseDelayed = resolve; });
    const delayedStarted = new Promise(resolve => {
      const scenario = {
        async liveTelemetry(health) {
          callCount += 1;
          if (callCount === 1) {
            return {
              ...health,
              inference: { ...health.inference, worker_pid: 4242 },
              rpc: { ...health.rpc, recent_timing_micros: [[500, 12000]] },
            };
          }
          if (callCount === 2) {
            resolve();
            await delayedGate;
            return {
              ...health,
              generation: 1,
              inference: { ...health.inference, worker_pid: 9999 },
              rpc: { ...health.rpc, recent_timing_micros: [[100, 77700]] },
            };
          }
          return health;
        },
      };
      t.after(() => releaseDelayed());
      t._telemetryScenario = scenario;
    });

    const { page, fixture } = await openModels(t, { scenario: t._telemetryScenario });
    await text(page, "[data-models-live-card]", "12.5 ms", 3500);
    await delayedStarted;

    fixture.setHealth({
      generation: 2,
      inference: { ...fixture.health.inference, worker_pid: 5151 },
      rpc: { ...fixture.health.rpc, recent_timing_micros: [[100, 3300]] },
    });
    await page.locator("#refresh").click();
    await text(page, "[data-models-live-card]", "5,151");
    await text(page, "[data-models-live-card]", "3.4 ms");

    releaseDelayed();
    await page.waitForTimeout(200);
    const cardText = await page.locator("[data-models-live-card]").textContent();
    assert.ok(cardText.includes("5,151") && cardText.includes("3.4 ms"));
    assert.equal(cardText.includes("9,999"), false);
    assert.equal(cardText.includes("77.8 ms"), false);
  });

  test("retired close request cannot open a confirmation dialog", async t => {
    const { page, fixture } = await openModels(t);
    await page.evaluate(() => window.dispatchEvent(new CustomEvent("respire-close-request")));
    assert.equal(await page.locator("dialog.close-confirm-dialog").count(), 0);
    assert.deepEqual(fixture.windowActions, []);
  });

  test("tray quickpanel expands at 1.25x scale with zero scrollbars and floats error tip", async t => {
    const fixture = await startModelsFixture({
      scenario: {
        status: { server_addr: "https://sync.example.invalid/very/long/path/that/must/not/wrap" },
        commands: {
          sync: () => ({ state: "failed", error: "Sync upstream unreachable" }),
        },
      },
    });
    const context = await browser.newContext({ viewport: { width: 360, height: 640 } });
    const errors = [];
    t.after(async () => {
      try { await context.close(); } finally { await fixture.close(); }
      assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
    });
    const page = await context.newPage();
    page.on("pageerror", error => errors.push(error.stack || error.message));
    page.on("console", message => { if (message.type() === "error") errors.push(message.text()); });
    await page.addInitScript(() => {
      localStorage.setItem("respire-appearance", JSON.stringify({ uiScale: 1.25 }));
    });
    await page.goto(`${fixture.url}quickpanel.html`);
    await page.waitForFunction(() => document.querySelectorAll(".qp-metrics .metric").length === 6);
    await page.waitForTimeout(100);
    assert.ok(fixture.panelSizes.length > 0);
    const sizedHeight = fixture.panelSizes.at(-1);
    await page.setViewportSize({ width: 360, height: sizedHeight });
    await page.waitForTimeout(100);

    const layout = await page.evaluate(() => {
      const body = document.querySelector(".qp-body");
      const footer = document.querySelector(".qp-footer");
      return {
        overflowY: getComputedStyle(body).overflowY,
        bodyFits: body.scrollHeight <= body.clientHeight + 1,
        docFits: document.documentElement.scrollHeight <= window.innerHeight + 1,
        footerY: footer.getBoundingClientRect().y,
      };
    });
    assert.equal(layout.overflowY, "hidden");
    assert.equal(layout.bodyFits, true);
    assert.equal(layout.docFits, true);

    const sizesBeforeError = fixture.panelSizes.length;
    await page.locator("#qp-sync").click();
    await page.locator("#notice.error").waitFor();
    const afterError = await page.evaluate(() => ({
      noticePos: getComputedStyle(document.querySelector("#notice")).position,
      footerY: document.querySelector(".qp-footer").getBoundingClientRect().y,
    }));
    assert.equal(afterError.noticePos, "fixed");
    assert.equal(afterError.footerY, layout.footerY);
    assert.equal(fixture.panelSizes.length, sizesBeforeError);
  });
}
