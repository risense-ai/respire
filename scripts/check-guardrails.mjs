#!/usr/bin/env node
// Respire Monorepo architecture and language guardrail checker (zero dependencies).
// Verifies:
// 1. No root Cargo.toml exists (forbids merging apps/core, apps/runtime, apps/cli into one Cargo workspace);
// 2. Any Cargo.toml under apps/core forbids I/O crates (rusqlite, sqlx, reqwest, ureq, axum, tiny_http);
// 3. Any Cargo.toml under apps/cli forbids ../runtime, ../core, and server/storage crates;
// 4. apps/client2/go.mod forbids go-sqlite3 or any sqlite3 driver;
// 5. contracts/runtime-api/openapi.yaml exists and starts with OpenAPI 3.1.0;
// 6. .github/workflows/*.yml count <= 5;
// 7. Zero CJK outside exact reviewed data in tracked text.

import fs from "node:fs";
import path from "node:path";
import { checkZeroCjk } from "./check-zero-cjk.mjs";
import { checkDocs } from "./check-docs.mjs";

const root = process.cwd();
const errors = [];

function walkFiles(dir, predicate, acc = []) {
  if (!fs.existsSync(dir)) return acc;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (
      entry.name === ".git" ||
      entry.name === "node_modules" ||
      entry.name === "target" ||
      entry.name === ".worktrees" ||
      entry.name === "vendor"
    ) {
      continue;
    }
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, predicate, acc);
    } else if (entry.isFile() && predicate(entry.name, full)) {
      acc.push(full);
    }
  }
  return acc;
}

// 1. Forbid root Cargo.toml
if (fs.existsSync(path.join(root, "Cargo.toml"))) {
  errors.push("Root Cargo.toml is forbidden: apps/core, apps/runtime, and apps/cli MUST keep isolated build manifests");
}

// 2. Forbid I/O crates inside apps/core
const forbiddenCorePatterns = [
  { label: "SQLite / SQL crates", regex: /\b(rusqlite|sqlx)\b/ },
  { label: "HTTP / network crates", regex: /\b(reqwest|ureq|axum|tiny_http)\b/ },
];

for (const cargoToml of walkFiles(path.join(root, "apps", "core"), (name) => name === "Cargo.toml")) {
  const text = fs.readFileSync(cargoToml, "utf8");
  const rel = path.relative(root, cargoToml).replace(/\\/g, "/");
  for (const rule of forbiddenCorePatterns) {
    if (rule.regex.test(text)) {
      errors.push(`${rel} violates Core pure-memory boundary: ${rule.label}`);
    }
  }
}

// 3. Forbid server/cross-app dependencies inside apps/cli
const forbiddenCliPatterns = [
  { label: "cross-app path dependency (runtime/core)", regex: /\.\.\/(runtime|core)\b|\bapps\/(runtime|core)\b/ },
  { label: "respire_storage", regex: /\brespire_storage\b/ },
  { label: "respire_core_sdk", regex: /\brespire_core_sdk\b/ },
  { label: "respire_app / respire_app_domain", regex: /\brespire_app(_domain)?\b/ },
  { label: "axum / tiny_http server crates", regex: /\b(axum|tiny_http)\b/ },
];

for (const cargoToml of walkFiles(path.join(root, "apps", "cli"), (name) => name === "Cargo.toml")) {
  const text = fs.readFileSync(cargoToml, "utf8");
  const rel = path.relative(root, cargoToml).replace(/\\/g, "/");
  for (const rule of forbiddenCliPatterns) {
    if (rule.regex.test(text)) {
      errors.push(`${rel} triggers CLI forbidden dependency rule: ${rule.label}`);
    }
  }
}

// 4. Forbid SQLite drivers inside apps/client2/go.mod
const client2GoMod = path.join(root, "apps", "client2", "go.mod");
if (fs.existsSync(client2GoMod)) {
  const goModText = fs.readFileSync(client2GoMod, "utf8");
  if (/go-sqlite3|\bsqlite3\b/i.test(goModText)) {
    errors.push("apps/client2/go.mod MUST NOT import go-sqlite3 or any SQLite driver");
  }
}

// 5. Verify the local OpenAPI contract header
const openapiPath = path.join(root, "contracts", "runtime-api", "openapi.yaml");

if (!fs.existsSync(openapiPath)) {
  errors.push("Missing OpenAPI contract: contracts/runtime-api/openapi.yaml");
} else if (!/^openapi: 3\.1\.0(?:\r?\n|$)/.test(fs.readFileSync(openapiPath, "utf8"))) {
  errors.push("contracts/runtime-api/openapi.yaml must start with openapi: 3.1.0");
}

// 6. Cap .github/workflows/*.yml count <= 5 and require 40-hex SHA-pinned remote actions across workflows & local composite actions.
const workflowsDir = path.join(root, ".github", "workflows");
const actionsDir = path.join(root, ".github", "actions");
const remoteActionPinRe = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_./-]+)?@[0-9a-f]{40}$/;
const wfFiles = fs.existsSync(workflowsDir)
  ? fs
      .readdirSync(workflowsDir, { withFileTypes: true })
      .filter((d) => d.isFile() && (d.name.endsWith(".yml") || d.name.endsWith(".yaml")))
      .map((d) => path.join(workflowsDir, d.name))
  : [];
if (wfFiles.length > 5) {
  errors.push(`.github/workflows has ${wfFiles.length} workflow files (limit: 5)`);
}
const actionFiles = walkFiles(actionsDir, (name) => name === "action.yml" || name === "action.yaml");
for (const file of [...wfFiles, ...actionFiles]) {
  const rel = path.relative(root, file).replace(/\\/g, "/");
  const lines = fs.readFileSync(file, "utf8").split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const m = lines[i].match(/^\s*(?:-\s*)?uses:\s*([^\s#]+)/);
    if (!m) continue;
    const ref = m[1].replace(/^['"]|['"]$/g, "");
    if (!ref.startsWith("./") && !remoteActionPinRe.test(ref)) {
      errors.push(`Workflow action must pin a 40-hex commit SHA (${rel}:${i + 1}): ${ref}`);
    }
  }
}

// 7. Scan all Git-tracked text and typed binary assets, without i18n path wildcards.
let cjk;
try {
  cjk = checkZeroCjk(root);
  errors.push(...cjk.reports);
} catch (error) {
  errors.push("Zero-CJK failed: " + error.message);
}

// 8. Forbid netstat subprocesses in Runtime/CLI production Rust, verify Client2 plugin console suppression, and pin the #184 IPv4 bind policy.
function stripRustCommentsAndInlineTests(source) {
  const noComments = source.replace(/\/\/[^\r\n]*/g, "");
  const out = [];
  let i = 0;
  while (i < noComments.length) {
    const rest = noComments.slice(i);
    const attrMatch = rest.match(/^#\[cfg\((?:all\()?\s*test\b[^\]]*\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z0-9_]+\s*\{/);
    if (attrMatch) {
      let depth = 1;
      i += attrMatch[0].length;
      while (i < noComments.length && depth > 0) {
        if (noComments[i] === "{") depth++;
        else if (noComments[i] === "}") depth--;
        i++;
      }
      continue;
    }
    out.push(noComments[i]);
    i++;
  }
  return out.join("");
}

for (const appDir of ["runtime", "cli"]) {
  for (const rsFile of walkFiles(path.join(root, "apps", appDir), (name) => name.endsWith(".rs"))) {
    const rel = path.relative(root, rsFile).replace(/\\/g, "/");
    if (/(?:^|\/)(?:tests|examples)\/|test[^/]*\.rs$/.test(rel)) continue;
    const prodText = stripRustCommentsAndInlineTests(fs.readFileSync(rsFile, "utf8"));
    if (/Command::new\(\s*"netstat(?:\.exe)?"\s*\)/s.test(prodText)) {
      errors.push(`${rel} MUST NOT spawn netstat.exe; use respire_spawn::tcp_listener_pid_on`);
    }
  }
}
const runtimeTcpListenerPath = path.join(root, "apps", "runtime", "spawn", "src", "tcp_listener.rs");
const cliTcpListenerPath = path.join(root, "apps", "cli", "spawn", "src", "tcp_listener.rs");
if (!fs.existsSync(runtimeTcpListenerPath) || !fs.existsSync(cliTcpListenerPath) ||
    !fs.readFileSync(runtimeTcpListenerPath).equals(fs.readFileSync(cliTcpListenerPath))) {
  errors.push("apps/runtime/spawn/src/tcp_listener.rs and apps/cli/spawn/src/tcp_listener.rs MUST remain byte-identical");
}
const pluginsWinPath = path.join(root, "apps", "client2", "internal", "desktop", "plugins_windows.go");
const pluginsGoPath = path.join(root, "apps", "client2", "internal", "desktop", "plugins.go");
const pluginsWinCode = fs.existsSync(pluginsWinPath) ? fs.readFileSync(pluginsWinPath, "utf8").replace(/\/\/[^\r\n]*/g, "") : "";
const pluginsGoCode = fs.existsSync(pluginsGoPath) ? fs.readFileSync(pluginsGoPath, "utf8").replace(/\/\/[^\r\n]*/g, "") : "";
if (!/CREATE_NO_WINDOW/.test(pluginsWinCode)) {
  errors.push("apps/client2/internal/desktop/plugins_windows.go MUST set CREATE_NO_WINDOW");
}
if (!/configurePluginCommand\s*\(\s*cmd\s*\)/.test(pluginsGoCode)) {
  errors.push("apps/client2/internal/desktop/plugins.go MUST call configurePluginCommand(cmd)");
}
const runtimeMainProd = stripRustCommentsAndInlineTests(fs.readFileSync(path.join(root, "apps", "runtime", "runtime", "src", "main.rs"), "utf8"));
const runtimeHttpProd = stripRustCommentsAndInlineTests(fs.readFileSync(path.join(root, "apps", "runtime", "crates", "commands", "src", "runtime_http.rs"), "utf8"));
const lanPolicyProd = stripRustCommentsAndInlineTests(fs.readFileSync(path.join(root, "apps", "runtime", "crates", "commands", "src", "runtime_http", "lan_auth.rs"), "utf8"));
const flagParser = runtimeMainProd.match(/^fn parse_flags\([\s\S]*?^\}/m)?.[0] ?? "";
const runtimeBinder = runtimeHttpProd.match(/^pub fn bind_runtime_with_lan\([\s\S]*?^\}/m)?.[0] ?? "";
if (!/\bvalidate_host_policy\s*\(\s*&flags\.host\s*,\s*flags\.allow_lan\s*\)\s*\?/.test(flagParser) ||
    !/\bresolve_bind_addr\s*\(\s*host\s*,\s*allow_lan\s*,/.test(runtimeBinder) ||
    !/\bvalidate_host_policy\s*\(\s*host\s*,\s*allow_lan\s*\)\s*\?/.test(lanPolicyProd) ||
    /#\s*\[\s*cfg(?:_attr)?\s*\(/.test(flagParser + runtimeBinder)) {
  errors.push("apps/runtime parse_flags and bind_runtime_with_lan MUST share validate_host_policy via resolve_bind_addr for both bind modes (#184)");
}
if (!/\bIpv4Addr::LOCALHOST\b/.test(lanPolicyProd) ||
    !/\bIpv4Addr::UNSPECIFIED\b/.test(lanPolicyProd) ||
    /\b(?:Ipv6Addr|SocketAddrV6)\b/.test(runtimeMainProd + runtimeHttpProd + lanPolicyProd)) {
  errors.push("apps/runtime parse_flags and bind_runtime_with_lan MUST enforce an IPv4-only bind policy (#184)");
}

// 9. Keep documentation links and subsystem source references current.
errors.push(...checkDocs(root).errors);

if (errors.length > 0) {
  console.error("Respire guardrail checks failed:");
  for (const err of errors) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.log(`Respire guardrails passed (0 violations across ${cjk.textFiles} tracked text files; ${cjk.assets} typed assets; ${cjk.reviewed} reviewed CJK data files).`);
