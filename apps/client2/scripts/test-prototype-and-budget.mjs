import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const client2Root = fileURLToPath(new URL("../", import.meta.url));
const repoRoot = fileURLToPath(new URL("../../../", import.meta.url));
const frontendRoot = path.join(client2Root, "internal/desktop/frontend");

const EXPECTED_PROTOTYPE_MAP = Object.freeze({
  accounts: "pages/accounts.js",
  diary: "memory/diary.js",
  grants: "pages/grants.js",
  injection: "pages/injection.js",
  models: "pages/models.js",
  organize: "pages/organize.js",
  overview: "pages/overview.js",
  quickpanel: "quickpanel.js",
  recall: "pages/recall.js",
  "session-import": "pages/session-import.js",
  settings: "pages/settings.js",
  "space-members": "pages/space-members.js",
  stats: "pages/stats.js",
  storage: "pages/storage.js",
  wizard: "onboarding/wizard.js",
  workspace: "memory/workspace.js",
});

function walk(dir, acc = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, acc);
    else if (entry.isFile()) acc.push(full);
  }
  return acc;
}

test("Client2 frontend assets stay within deterministic size budgets", () => {
  const budgets = { ".js": 620_000, ".css": 210_000, ".html": 15_000 };
  const totals = { ".js": 0, ".css": 0, ".html": 0 };
  for (const file of walk(frontendRoot)) {
    const rel = path.relative(frontendRoot, file).replace(/\\/g, "/");
    if (rel.startsWith("fonts/")) continue;
    const ext = path.extname(file).toLowerCase();
    const size = fs.statSync(file).size;
    if (ext in totals) totals[ext] += size;
    if ([".js", ".css", ".html", ".svg", ".json"].includes(ext)) {
      assert.ok(size <= 65_536, `Asset exceeds 64 KiB single-file cap: ${rel} (${size} bytes)`);
    }
  }
  for (const [ext, cap] of Object.entries(budgets)) {
    assert.ok(totals[ext] <= cap, `Frontend ${ext} bundle total ${totals[ext]} exceeds budget ${cap}`);
  }
});

test("all 16 prototype pages match Client2 views, fluid tokens, and zero OpenAPI route gaps", () => {
  const pagesDir = path.join(repoRoot, "prototypes/pages");
  const protoPages = fs.readdirSync(pagesDir)
    .filter((name) => name.endsWith(".html"))
    .map((name) => name.slice(0, -5))
    .sort();
  assert.deepEqual(protoPages, Object.keys(EXPECTED_PROTOTYPE_MAP).sort());

  for (const [name, relFrontend] of Object.entries(EXPECTED_PROTOTYPE_MAP)) {
    const protoHtml = fs.readFileSync(path.join(pagesDir, `${name}.html`), "utf8");
    assert.ok(protoHtml.includes("../tokens/tokens.css"), `Prototype ${name}.html must link ../tokens/tokens.css`);
    assert.ok(fs.existsSync(path.join(frontendRoot, relFrontend)), `Missing Client2 module for ${name}: ${relFrontend}`);
  }

  const tokensCss = fs.readFileSync(path.join(repoRoot, "prototypes/tokens/tokens.css"), "utf8");
  const clientCss = fs.readFileSync(path.join(frontendRoot, "dashboard.part1.css"), "utf8");
  const fluidClamp = "clamp(14px, 0.5rem + 0.62vw, 18.8px)";
  assert.ok(tokensCss.includes(fluidClamp), "prototypes/tokens/tokens.css missing canonical fluid scale");
  assert.ok(clientCss.includes(fluidClamp), "dashboard.part1.css missing canonical fluid scale");
  for (const prop of ["--bg:", "--panel:", "--muted:"]) {
    assert.ok(clientCss.includes(prop), `dashboard.part1.css missing token ${prop}`);
  }

  const gaps = JSON.parse(fs.readFileSync(path.join(repoRoot, "apps/runtime/scripts/v1-reviewed-route-gaps.json"), "utf8"));
  assert.deepEqual(gaps, [], "v1-reviewed-route-gaps.json must remain empty ([])");
});
