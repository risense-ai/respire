import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { findChromium, loadPlaywright, resolvePlaywright } from "./test-models-e2e.mjs";

const cwd = fileURLToPath(new URL("../", import.meta.url));
const env = { ...process.env };
function run(command, args) {
  const result = spawnSync(command, args, { cwd, env, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0)
    throw new Error(`${command} ${args.join(" ")} exited with ${result.status ?? result.signal}`);
}

for (const [suite, testRunner] of [
  ["account-session-state", false],
  ["client-refresh", false],
  ["download-dialog", true],
  ["runtime-operations", true],
  ["models-page", true],
  ["settings-proxy", false],
  ["settings-lan", false],
  ["telemetry-timer", true],
  ["prototype-and-budget", true],
]) {
  const file = suite === "prototype-and-budget" ? "scripts/test-prototype-and-budget.mjs" : `scripts/test-${suite}.cjs`;
  run(process.execPath, [...(testRunner ? ["--test"] : []), file]);
}

let temporary;
const tempRoot = resolve(tmpdir());
try {
  if (!env.PLAYWRIGHT_CORE_PATH) {
    temporary = mkdtempSync(join(tempRoot, "respire-frontend-ci-"));
    const args = ["install", "--prefix", temporary, "--no-save", "--no-package-lock", "playwright-core@1.56.1"];
    if (process.platform === "win32") {
      const npmCLI = env.npm_execpath || join(process.execPath, "../node_modules/npm/bin/npm-cli.js");
      run(process.execPath, [npmCLI, ...args]);
    } else run("npm", args);
    env.PLAYWRIGHT_CORE_PATH = join(temporary, "node_modules/playwright-core");
  } else env.PLAYWRIGHT_CORE_PATH = resolve(env.PLAYWRIGHT_CORE_PATH);
  const { chromium } = loadPlaywright(env.PLAYWRIGHT_CORE_PATH);
  let executable = findChromium(chromium, env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH);
  if (!executable && env.CI) {
    const cli = join(dirname(resolvePlaywright(env.PLAYWRIGHT_CORE_PATH)), "cli.js");
    run(process.execPath, [cli, "install", "--with-deps", "chromium"]);
    executable = findChromium(chromium);
  }
  if (!executable) throw new Error("Set PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH to a Chromium browser");
  env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH = executable;
  run(process.execPath, ["scripts/test-models-e2e.mjs"]);
  run(process.execPath, ["scripts/test-local-recall-e2e.mjs"]);
  run(process.execPath, ["scripts/test-library-readiness-e2e.mjs"]);
  run(process.execPath, ["scripts/test-library-create-e2e.mjs"]);
  run(process.execPath, ["scripts/test-library-migrate-e2e.mjs"]);
  run(process.execPath, ["scripts/test-sync-readiness-e2e.mjs"]);
  // Fresh/migrated library owners, login disclosure and explicit binding in en/zh.
  run(process.execPath, ["scripts/test-sync-bind-e2e.mjs"]);
  run(process.execPath, ["scripts/test-accounts-migration-e2e.mjs"]);
  run(process.execPath, ["scripts/test-ui-retirement-e2e.mjs"]);
  run(process.execPath, ["scripts/test-quickpanel-e2e.mjs"]);
  run(process.execPath, ["scripts/test-core-flows-e2e.mjs"]);
  run(process.execPath, ["scripts/test-v1-flows-e2e.mjs"]);
  // Settings has no LAN controls; Developer & Agent owns the bilingual LAN/token flow.
  run(process.execPath, ["scripts/test-settings-lan-e2e.mjs"]);
  run(process.execPath, ["scripts/test-settings-minimal-e2e.mjs"]);
  run(process.execPath, ["scripts/test-telemetry-e2e.mjs"]);
  run(process.execPath, ["scripts/test-feedback-e2e.mjs"]);
  // All 19 catalog logos, read-only discovery, prompt copying, MCP and onboarding (en/zh).
  run(process.execPath, ["scripts/test-integrations-stream-e2e.mjs"]);
  run(process.execPath, ["scripts/test-layout-stability-e2e.mjs"]);
  run(process.execPath, ["scripts/test-desktop-text-overflow-e2e.mjs"]);
} finally {
  if (temporary && dirname(resolve(temporary)) === tempRoot) rmSync(temporary, { recursive: true, force: true });
}
