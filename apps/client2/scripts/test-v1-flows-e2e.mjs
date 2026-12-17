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

test("Client2 V1 flows: grants, organize, session-import, settings files, index rebuild, diary search, and space switch", { timeout: 60000 }, async (t) => {
  let activeSpace = "main";
  const calls = [];
  const grantsBySpace = {
    main: [{ id: "grant-1", root_id: "seed-1", label: "Main Grant", revoked: false }],
    work: [{ id: "grant-w1", root_id: "work-1", label: "Work Space Grant", revoked: false }],
  };
  let seq = 1;

  const scenario = {
    state: {},
    status: { unlocked: true },
    operations: [],
    fileDialog: ({ kind }) => `C:/fixture/${kind}-target.json`,
    commands: {
      account_list: () => ok([{ name: "Main Profile", dir: "C:/fixture/main", current: true }]),
      space_list: () => ok([
        { id: "main", name: "Main Space", current: activeSpace === "main", is_main: true },
        { id: "work", name: "Work Space", current: activeSpace === "work" },
      ]),
      space_use: ({ name }) => {
        assert.equal(name, "v1:work");
        activeSpace = "work";
        calls.push(["space_use", name]);
        return ok([], { space_id: activeSpace });
      },
      capabilities: () => ok(),
      status: () => ok([], { local_alive: 2, workspace: "normal", unlocked: true }),
      memory_revision: () => ok([], { revision: `rev-${activeSpace}-${seq}` }),
      memory_list: () => ok([{
        id: activeSpace === "work" ? "work-mem-1" : "main-mem-1",
        title: activeSpace === "work" ? "Work Space Memory" : "Main Space Memory",
        content: "Body",
        kind: "context",
        importance: "important",
        tags: [],
        updated_at: "2026-12-01T00:00:00Z",
      }]),
      grant_list: () => ok(grantsBySpace[activeSpace] ?? []),
      grant_create: ({ root, label }) => {
        calls.push(["grant_create", root, label]);
        const created = { id: `grant-${++seq}`, root_id: root, label, revoked: false };
        grantsBySpace[activeSpace].push(created);
        return ok(created, { id: created.id });
      },
      grant_revoke: ({ id }) => {
        calls.push(["grant_revoke", id]);
        const target = grantsBySpace[activeSpace].find((g) => g.id === id);
        if (target) target.revoked = true;
        return ok({ id, revoked: true });
      },
      organize_suggestions: () => ok({
        suggests: [{
          orphan: { id: "seed-1", title: "Orphan Note" },
          target: { id: "root-1", title: "Target Root" },
        }],
      }),
      organize_duplicates: () => {
        calls.push(["organize_duplicates"]);
        return ok({ groups: [], report: "No duplicate clusters" });
      },
      organize_audit: () => {
        calls.push(["organize_audit"]);
        return ok({ issues: [], report: "Tree audit clean" });
      },
      organize_plan: () => {
        calls.push(["organize_plan"]);
        return ok({ ops: [{ id: "seed-1", parent: "root-1" }], report: "Organize plan ready" });
      },
      organize_resort_preview: ({ spec }) => {
        calls.push(["organize_resort_preview", Boolean(spec)]);
        return ok({ ops: [{ id: "seed-1", parent: "root-1" }], valid: true });
      },
      organize_resort_apply: ({ spec }) => {
        calls.push(["organize_resort_apply", Boolean(spec)]);
        return ok({ applied: 1 }, { applied: 1 });
      },
      organize_classify: ({ auto }) => {
        calls.push(["organize_classify", Boolean(auto)]);
        return ok({ mode: auto ? "auto" : "standard", applied: auto ? 1 : 0, items: [], ops: [] }, { applied: auto ? 1 : 0 });
      },
      session_import_targets: () => ok([{ id: "codex", name: "Codex", installed: true }]),
      session_import_preview: () => {
        calls.push(["session_import_preview"]);
        return ok(
          { sessions: [{ id: "sess-1", platform: "codex", cwd: "/fixture/repo", model: "gpt-test" }] },
          { pending: 1, scanned: 1, skipped_imported: 0, deferred_by_limit: 0, by_platform: [{ id: "codex", count: 1 }] },
        );
      },
      session_import_apply: () => {
        calls.push(["session_import_apply"]);
        return ok({ imported: 1, scanned: 1, skipped_imported: 0, deferred_by_limit: 0, no_installed_stores: false, by_platform: [{ id: "codex", count: 1 }] }, { imported: 1 });
      },
      memory_export: ({ path }) => {
        calls.push(["memory_export", path]);
        return ok({ path, count: 2 });
      },
      memory_backup: ({ path }) => {
        calls.push(["memory_backup", path]);
        return ok({ path, count: 2 });
      },
      memory_share_preview: ({ path }) => {
        calls.push(["memory_share_preview", path]);
        return ok({}, { root: "Shared Root", entries: 3, chars: 120, candidates: [] });
      },
      memory_share_import: ({ path }) => {
        calls.push(["memory_share_import", path]);
        return ok({}, { imported: 3, skipped: 0, orphaned: 0 });
      },
      index_rebuild: () => {
        calls.push(["index_rebuild"]);
        return ok({}, { rebuilt: true });
      },
      diary_list: () => ok([]),
      diary_search: ({ query }) => {
        calls.push(["diary_search", query]);
        return ok({
          fragments: [{
            source_id: "src-1",
            fragment_id: "frag-1",
            source_version: "v1",
            title: "Diary Hit Title",
            snippet: "Matched diary snippet",
          }],
        });
      },
      diary_fragment: ({ source_id, fragment_id }) => {
        calls.push(["diary_fragment", source_id, fragment_id]);
        return ok({ source_id, fragment_id, text: "Full diary fragment body" });
      },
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

  // 1. Grants: create + revoke
  await page.goto(`${fixture.url}#grants`);
  await page.waitForFunction(() => document.body.textContent.includes("Main Grant"));
  await page.locator("[data-create]").click();
  let dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('input[name="root"]').fill("seed-1");
  await dialog.locator('input[name="label"]').fill("Created V1 Grant");
  await dialog.locator('button[type="submit"]').click();
  await page.locator("dialog.wide[open]").waitFor();
  await page.keyboard.press("Escape");
  await page.locator("dialog[open]").waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.body.textContent.includes("Created V1 Grant"));
  await page.locator('[data-revoke="grant-1"]').click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });

  // 2. Organize: duplicates, audit, plan, resort preview/apply, classify (standard + auto)
  await page.goto(`${fixture.url}#organize`);
  await page.locator('[data-analyze="duplicates"]').click();
  await page.waitForFunction(() => document.querySelector("[data-report]")?.textContent.includes("No duplicate clusters"));
  await page.locator('[data-analyze="audit"]').click();
  await page.waitForFunction(() => document.querySelector("[data-report]")?.textContent.includes("Tree audit clean"));
  await page.locator('[data-analyze="plan"]').click();
  await page.waitForFunction(() => document.querySelector("[data-report]")?.textContent.includes("Organize plan ready"));
  await page.locator('[data-analyze="suggestions"]').click();
  await page.locator('[data-suggestion="0"]').waitFor();
  await page.locator('[data-suggestion="0"]').click();
  await page.waitForFunction(() => !document.querySelector("[data-plan-apply]")?.disabled);
  await page.locator("[data-plan-apply]").click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.locator('[data-ai] button[type="submit"]').click();
  await page.waitForFunction(() => document.querySelector("[data-ai-result]")?.textContent.includes("standard"));
  await page.locator("[data-ai-apply]").click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.querySelector("[data-ai-result]")?.textContent.includes("auto"));

  // 3. Session import: preview + apply
  await page.goto(`${fixture.url}#session-import`);
  await page.locator("[data-preview]").waitFor();
  await page.locator("[data-preview]").click();
  await page.waitForFunction(() => document.body.textContent.includes("/fixture/repo"));
  await page.locator("[data-apply]").click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.querySelector("[data-apply-result]")?.textContent?.length > 0);

  // 4. Settings file ops: export, backup, share preview -> share import
  await page.goto(`${fixture.url}#settings`);
  await page.locator('[data-file="export"]').click();
  await page.waitForFunction(() => !document.querySelector('[data-file="export"]')?.disabled);
  await page.locator('[data-file="backup"]').click();
  await page.waitForFunction(() => !document.querySelector('[data-file="backup"]')?.disabled);
  await page.locator('[data-file="share-import"]').click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => !document.querySelector('[data-file="share-import"]')?.disabled);

  // 5. Models: index_rebuild
  await page.goto(`${fixture.url}#models`);
  await page.locator('[data-model="rebuild"]').waitFor();
  await page.locator('[data-model="rebuild"]').click();
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('button[type="submit"]').click();
  await dialog.waitFor({ state: "hidden" });

  // 6. Diary: diary_search -> diary_fragment
  await page.goto(`${fixture.url}#diary`);
  await page.locator("[data-search]").waitFor();
  await page.locator("[data-search]").evaluate((el) => el.click());
  dialog = page.locator("dialog[open]");
  await dialog.waitFor();
  await dialog.locator('input[name="query"]').fill("architecture");
  await dialog.locator('button[type="submit"]').click();
  await dialog.locator("[data-fragment]").waitFor();
  await dialog.locator("[data-fragment]").click();
  await page.waitForFunction(() => document.body.textContent.includes("Full diary fragment body"));
  while (await page.locator("dialog[open]").count()) {
    await page.keyboard.press("Escape");
  }

  // 7. Accounts: space switch invalidation / fresh reload
  await page.goto(`${fixture.url}#accounts`);
  await page.locator('[data-space-use="v1:work"]').waitFor();
  await page.locator('[data-space-use="v1:work"]').click();
  await page.locator('[data-space-use="v1:work"]').waitFor({ state: "detached" });
  await page.goto(`${fixture.url}#grants`);
  await page.waitForFunction(() => document.body.textContent.includes("Work Space Grant"));

  for (const expected of [
    "grant_create",
    "grant_revoke",
    "organize_duplicates",
    "organize_audit",
    "organize_plan",
    "organize_resort_preview",
    "organize_resort_apply",
    "organize_classify",
    "session_import_preview",
    "session_import_apply",
    "memory_export",
    "memory_backup",
    "memory_share_preview",
    "memory_share_import",
    "index_rebuild",
    "diary_search",
    "diary_fragment",
    "space_use",
  ]) {
    assert.ok(calls.some((c) => c[0] === expected), `Expected ${expected} to be invoked, got ${JSON.stringify(calls)}`);
  }
});
