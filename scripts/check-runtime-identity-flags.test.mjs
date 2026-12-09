import assert from "node:assert/strict";
import { cpSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { checkRuntimeIdentityFlags } from "./check-runtime-identity-flags.mjs";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));
const relevantFiles = [
  "apps/runtime/runtime/src/main.rs",
  "apps/cli/spawn/src/process_identity.rs",
  "apps/runtime/spawn/src/process_identity.rs",
  "apps/cli/crates/commands/src/rpc/process.rs",
  "apps/runtime/crates/commands/src/net_rpc/parts/wait_until_exited.rs",
];

function withFixtureRoot(mutate) {
  const tempRoot = mkdtempSync(join(tmpdir(), "respire-rt-flags-"));
  try {
    for (const rel of relevantFiles) {
      const dest = join(tempRoot, rel);
      mkdirSync(dirname(dest), { recursive: true });
      cpSync(join(repoRoot, rel), dest);
    }
    mutate(tempRoot);
    return checkRuntimeIdentityFlags(tempRoot);
  } finally {
    rmSync(tempRoot, { recursive: true, force: true });
  }
}

test("current repository passes runtime identity flag alignment guardrail", () => {
  const result = checkRuntimeIdentityFlags(repoRoot);
  assert.deepEqual(result.errors, []);
  assert.equal(result.checkedSites, 4);
  assert.ok(result.servingBoolFlags.includes("--allow-lan"));
  assert.ok(result.servingBoolFlags.includes("--foreground"));
});

test("fails when main.rs adds a serving flag missing from Windows spawn allowlist", () => {
  const result = withFixtureRoot((root) => {
    const mainPath = join(root, "apps/runtime/runtime/src/main.rs");
    const main = readFileSync(mainPath, "utf8").replace(
      '"--allow-lan" => flags.allow_lan = true,',
      '"--allow-lan" => flags.allow_lan = true,\n            "--new-flag" => flags.allow_lan = true,',
    );
    writeFileSync(mainPath, main);
  });
  assert.ok(result.errors.some((e) => e.includes("apps/cli/spawn/src/process_identity.rs") && e.includes("--new-flag")));
});

test("fails when Linux runtime wait_until_exited.rs misses a serving flag", () => {
  const result = withFixtureRoot((root) => {
    const target = join(root, "apps/runtime/crates/commands/src/net_rpc/parts/wait_until_exited.rs");
    const text = readFileSync(target, "utf8").replace(
      '"--json" | "--supervised" | "--allow-lan" | "--foreground" | "serve" => {}',
      '"--json" | "--supervised" | "--foreground" | "serve" => {}',
    );
    writeFileSync(target, text);
  });
  assert.ok(result.errors.some((e) => e.includes("wait_until_exited.rs") && e.includes("--allow-lan")));
});

test("fails when a non-serving flag like --version is added to an allowlist or standalone arm", () => {
  const result = withFixtureRoot((root) => {
    const target = join(root, "apps/cli/crates/commands/src/rpc/process.rs");
    const text = readFileSync(target, "utf8").replace(
      '"--json" | "--supervised" | "--allow-lan" | "--foreground" | "serve" => {}',
      '"--json" | "--supervised" | "--allow-lan" | "--foreground" | "serve" => {}\n                "--version" => {}',
    );
    writeFileSync(target, text);
  });
  assert.ok(result.errors.some((e) => e.includes("--version")));
});

test("fails when Windows spawn adds an extra branch for --version or an unknown flag", () => {
  const result = withFixtureRoot((root) => {
    const target = join(root, "apps/cli/spawn/src/process_identity.rs");
    const text = readFileSync(target, "utf8").replace(
      '} else {\n                return Ok(false);',
      '} else if arguments.is(index, "--version") {\n                index += 1;\n            } else {\n                return Ok(false);',
    );
    writeFileSync(target, text);
  });
  assert.ok(result.errors.some((e) => e.includes("--version")));
});

test("ignores commented-out flags and brace characters in comments or char literals", () => {
  const result = withFixtureRoot((root) => {
    const mainPath = join(root, "apps/runtime/runtime/src/main.rs");
    const main = readFileSync(mainPath, "utf8").replace(
      '"--allow-lan" => flags.allow_lan = true,',
      '// } fake brace in comment\n            "--allow-lan" => flags.allow_lan = true,',
    );
    writeFileSync(mainPath, main);

    const unixPath = join(root, "apps/cli/crates/commands/src/rpc/process.rs");
    const unix = readFileSync(unixPath, "utf8").replace(
      '"--host" if args.next().is_some_and(|value| !value.is_empty()) => {}',
      '// "--host" if args.next().is_some_and(|value| !value.is_empty()) => {}',
    );
    writeFileSync(unixPath, unix);
  });
  assert.ok(result.errors.some((e) => e.includes("process.rs") && e.includes("--host")));
});

test("fails closed when an allowlist function is missing or unparseable", () => {
  const result = withFixtureRoot((root) => {
    const target = join(root, "apps/runtime/spawn/src/process_identity.rs");
    writeFileSync(target, "// corrupted\n");
  });
  assert.ok(result.errors.some((e) => e.includes("apps/runtime/spawn/src/process_identity.rs")));
});
