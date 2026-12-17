import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { startModelsFixture } from "./models-e2e-fixture.mjs";
import { findChromium, loadPlaywright } from "./test-models-e2e.mjs";

let browser;
before(async () => {
  const { chromium } = loadPlaywright();
  const executablePath = findChromium(chromium);
  assert.ok(executablePath, "Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
  browser = await chromium.launch({ executablePath, headless: true });
});
after(() => browser?.close());

const ok = (details = [], summary = {}) => ({ envelope: { status: "ok", summary, details } });

test("Client2 core flows: overview, memory create/search/delete, spaces, and diary", { timeout: 60000 }, async (t) => {
  const store = new Map([
    ["seed-1", {
      id: "seed-1",
      title: "Seeded Architecture Note",
      content: "Initial seeded memory body for recall verification.",
      kind: "context",
      importance: "important",
      tags: ["seed"],
      updated_at: "2026-12-01T00:00:00Z",
    }],
  ]);
  let seq = 1;
  const searchQueries = [];
  const diaryMonths = [];
  const now = new Date();
  const todayMonth = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;

  const scenario = {
    state: {},
    status: { unlocked: true },
    operations: [],
    commands: {
      account_list: () => ok([{ name: "Main Profile", dir: "C:/fixture/main", current: true }]),
      space_list: () => ok([
        { id: "main", name: "Main Space", current: true },
        { id: "work", name: "Work Space", current: false },
      ]),
      capabilities: () => ok(),
      status: () => ok([], { local_alive: store.size, workspace: "normal", unlocked: true }),
      memory_revision: () => ok([], { revision: `rev-${seq}` }),
      memory_list: () => ok([...store.values()]),
      memory_show: ({ id }) => {
        const entry = store.get(id);
        assert.ok(entry, `Missing memory ${id}`);
        return ok({ entry });
      },
      memory_create: (args) => {
        const id = `created-${++seq}`;
        const entry = {
          id,
          title: args.title,
          content: args.content,
          kind: args.type || "context",
          importance: args.importance || "important",
          tags: args.tags ? String(args.tags).split(",").map((s) => s.trim()).filter(Boolean) : [],
          updated_at: new Date().toISOString(),
        };
        store.set(id, entry);
        return ok({ entry }, { id, action: "created" });
      },
      memory_delete: ({ id }) => {
        assert.ok(store.delete(id), `Delete missing memory ${id}`);
        return ok({ id }, { id, deleted: true });
      },
      memory_recall: ({ query }) => {
        const q = String(query || "").toLowerCase();
        const hits = [...store.values()].filter(
          (item) => item.title.toLowerCase().includes(q) || item.content.toLowerCase().includes(q),
        );
        return ok(hits.map((item, i) => ({ ...item, score: 0.95 - i * 0.05 })));
      },
      memory_search: ({ query }) => {
        searchQueries.push(query);
        const q = String(query || "").toLowerCase();
        const hits = [...store.values()].filter(
          (item) => item.title.toLowerCase().includes(q) || item.content.toLowerCase().includes(q),
        );
        return ok(hits.map((item, i) => ({ ...item, score: 0.95 - i * 0.05 })));
      },
      diary_list: ({ from }) => {
        const m = String(from || "").slice(0, 7);
        diaryMonths.push(m);
        return ok(m === todayMonth ? [{
          id: "diary-1",
          title: "Fixture Diary Entry",
          content: "Daily log entry body",
          created_at: now.toISOString(),
        }] : []);
      },
      grant_list: () => ok([{
        id: "grant-1",
        root_id: "seed-1",
        label: "Fixture Grant Label",
        revoked: false,
      }]),
      organize_suggestions: () => ok({
        suggests: [{
          orphan: { id: "seed-1", title: "Seeded Architecture Note" },
          target: { id: "root-1", title: "Fixture Parent Node" },
        }],
      }),
    },
  };

  const fixture = await startModelsFixture({ scenario });
  const errors = [];
  let context;
  t.after(async () => {
    try { await context?.close(); } finally { await fixture.close(); }
    assert.deepEqual([...errors, ...fixture.errors.map(String)], []);
  });

  context = await browser.newContext({ viewport: { width: 1280, height: 860 }, reducedMotion: "reduce" });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  page.on("pageerror", (err) => errors.push(err.stack || err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") errors.push(msg.text());
  });

  await page.goto(`${fixture.url}#overview`);
  await page.locator("[data-overview-summary]").waitFor();
  await page.waitForFunction(() => document.body.textContent.includes("memories"));

  await page.goto(`${fixture.url}#memories`);
  await page.waitForFunction(() => document.body.textContent.includes("Seeded Architecture Note"));

  // Create a new memory via the editor dialog.
  await page.locator("[data-new]").click();
  const dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('input[name="title"]').fill("E2E Created Memory");
  await dialog.locator('textarea[name="content"]').fill("Created memory content for E2E verification.");
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.body.textContent.includes("E2E Created Memory"));

  // Search via memory_search and confirm non-matching seeded item is filtered out.
  await page.locator("[data-search]").fill("E2E Created");
  await page.locator("[data-search-submit]").click();
  await page.waitForFunction(() =>
    document.body.textContent.includes("E2E Created Memory") &&
    !document.body.textContent.includes("Seeded Architecture Note"),
  );
  assert.deepEqual(searchQueries, ["E2E Created"]);

  // Select and delete the created memory, then confirm removal.
  await page.getByText("E2E Created Memory").first().click();
  await page.locator("[data-delete]").click();
  const confirmDialog = page.locator("dialog[open]");
  await confirmDialog.waitFor();
  await confirmDialog.locator('button[type="submit"]').click();
  await confirmDialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => !document.body.textContent.includes("E2E Created Memory"));
  assert.equal(store.has("created-2"), false);

  // Verify diary view renders loaded diary entry, month navigation, and Today button recovery.
  await page.goto(`${fixture.url}#diary`);
  await page.locator("[data-calendar]").waitFor();
  await page.waitForFunction(() => document.querySelector("[data-entries]")?.textContent.includes("Fixture Diary Entry"));
  const initialMonth = await page.locator("[name=month]").inputValue();
  await page.locator("[data-prev]").click();
  await page.waitForFunction(
    (prev) =>
      document.querySelector("[name=month]")?.value !== prev &&
      !document.querySelector("[data-entries]")?.textContent.includes("Fixture Diary Entry"),
    initialMonth,
  );
  await page.locator("[data-today]").click();
  await page.waitForFunction(
    (want) =>
      document.querySelector("[name=month]")?.value === want &&
      document.querySelector("[data-entries]")?.textContent.includes("Fixture Diary Entry"),
    initialMonth,
  );
  assert.ok(
    diaryMonths.length >= 3 &&
      diaryMonths[0] === initialMonth &&
      diaryMonths.some((m) => m !== initialMonth) &&
      diaryMonths.at(-1) === initialMonth,
    `expected diary_list calls across prev -> today, got ${JSON.stringify(diaryMonths)}`,
  );

  await page.goto(`${fixture.url}#accounts`);
  await page.waitForFunction(() =>
    document.body.textContent.includes("Main Profile") &&
    document.body.textContent.includes("Work Space"),
  );

  await page.goto(`${fixture.url}#grants`);
  await page.waitForFunction(() => document.body.textContent.includes("Fixture Grant Label"));

  await page.goto(`${fixture.url}#organize`);
  await page.locator("[data-analyze=suggestions]").click();
  await page.waitForFunction(() => document.querySelector("[data-report]")?.textContent.includes("Fixture Parent Node"));

  await page.goto(`${fixture.url}#settings`);
  await page.locator('[data-pref-group="closeBehavior"]').waitFor();
});
