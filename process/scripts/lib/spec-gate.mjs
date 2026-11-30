// Process CLI helpers for Mode A spec-first gate: hooks-install, spec-check, spec-unlock, spec-status.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import {
  evaluateSpecGate,
  loadUnlockReceipt,
  resolveBaseRef,
  verifySpecRefExists,
} from "../../../scripts/check-spec-gate.mjs";
import {
  SPEC_ANCHOR_RE,
  SURFACE_RULES,
  normalizePath,
  triggeredRulesForFiles,
} from "../../../scripts/sync-surfaces.mjs";

const PLACEHOLDER_RE = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;

function git(cwd, args) {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"] }).trim();
}

function loadFeatureInventory(root) {
  const invPath = path.join(root, "openspec", "feature-inventory.json");
  if (!fs.existsSync(invPath)) return null;
  try {
    return JSON.parse(fs.readFileSync(invPath, "utf8"));
  } catch {
    return null;
  }
}

export function cmdHooksInstall({ root }) {
  const hooksDir = path.join(root, ".githooks");
  for (const hook of ["pre-commit", "pre-push"]) {
    if (!fs.existsSync(path.join(hooksDir, hook))) {
      console.error(`Missing repository hook: .githooks/${hook}`);
      process.exit(1);
    }
  }
  git(root, ["config", "core.hooksPath", ".githooks"]);
  console.log("Installed repository Git hooks (core.hooksPath=.githooks).");
  console.log("  - pre-commit: enforces Mode A Resource-First gate (scripts/check-spec-gate.mjs --staged)");
  console.log("  - pre-push  : runs validate-openspec, check-guardrails, check-feature-inventory, and check-sync-alignment");
}

export function cmdSpecCheck({ root }, args) {
  let scope = null;
  const files = [];
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === "--scope") {
      scope = args[i + 1] || null;
      i += 1;
    } else if (args[i] === "--files") {
      while (i + 1 < args.length && !args[i + 1].startsWith("--")) {
        files.push(args[i + 1]);
        i += 1;
      }
    } else if (!args[i].startsWith("--")) {
      files.push(args[i]);
    }
  }

  let rules = [];
  if (files.length > 0) {
    rules = triggeredRulesForFiles(files.map(normalizePath));
  } else if (scope) {
    const matched = SURFACE_RULES.filter((r) => r.id === scope || r.id.includes(scope));
    if (matched.length === 0) {
      console.error(`Unknown surface scope '${scope}'. Available: ${SURFACE_RULES.map((r) => r.id).join(", ")}`);
      process.exit(1);
    }
    rules = matched;
  } else {
    rules = SURFACE_RULES.filter((r) => r.id !== "apps-product");
  }

  const inv = loadFeatureInventory(root);
  const reqEntries = inv?.requirements ? Object.entries(inv.requirements) : [];

  console.log("=== Respire Mode A Resource Check ===");
  if (rules.length === 0) {
    console.log("Target files are outside governed apps/ product surfaces (no Resource gate required).");
    return;
  }

  for (const rule of rules) {
    console.log(`\nSurface: ${rule.id}`);
    console.log(`  Required Resource : ${rule.supportPaths}`);
    console.log(`  Governing Docs    : ${rule.recommendedSpecs.join(", ")}`);
    const relatedReqs = reqEntries
      .filter(([, meta]) => meta.surface === rule.id)
      .map(([id, meta]) => `${id} (${meta.spec})`);
    if (relatedReqs.length > 0) {
      console.log(`  Tracked REQ-* IDs : ${relatedReqs.join("; ")}`);
    }
  }

  if (files.length > 0) {
    const verdict = evaluateSpecGate({ repoRoot: root, targetFiles: files, mode: "pre-write" });
    console.log(`\nCurrent Gate Status : ${verdict.allowed ? "UNLOCKED" : "LOCKED"}`);
    console.log(`Detail              : ${verdict.reason}`);
  }
}

export function cmdSpecUnlock({ root }, args) {
  if (args.includes("--clear")) {
    const gitDir = path.resolve(root, git(root, ["rev-parse", "--git-dir"]));
    const receiptPath = path.join(gitDir, "respire-spec-gate.json");
    if (fs.existsSync(receiptPath)) {
      fs.unlinkSync(receiptPath);
      console.log("Cleared worktree bugfix spec-unlock receipt.");
    } else {
      console.log("No active spec-unlock receipt found.");
    }
    return;
  }

  const isBugfix = args.includes("--bugfix");
  const refIdx = args.indexOf("--ref");
  const reasonIdx = args.indexOf("--reason");
  const ref = refIdx >= 0 ? String(args[refIdx + 1] || "").trim() : "";
  const reason = reasonIdx >= 0 ? String(args[reasonIdx + 1] || "").trim() : "";

  if (!isBugfix || !ref || !reason) {
    console.error('Usage: node process/scripts/respire-process.mjs spec-unlock --bugfix --ref <REQ-ID|L-NNN|openspec/specs/...> --reason "<why>"');
    console.error("       node process/scripts/respire-process.mjs spec-unlock --clear");
    process.exit(1);
  }

  const branch = git(root, ["rev-parse", "--abbrev-ref", "HEAD"]);
  if (branch === "main" || branch === "master") {
    console.error(`Refusing spec-unlock on protected branch '${branch}'. Create a worktree feature branch first.`);
    process.exit(1);
  }
  if (!SPEC_ANCHOR_RE.test(ref) || !verifySpecRefExists(root, ref)) {
    console.error(`Invalid or unknown spec reference '${ref}'. Use an existing REQ-XXX-000, L-NNN, or openspec/specs/<domain>/spec.md.`);
    process.exit(1);
  }
  if (reason.replace(/\s+/g, "").length < 5 || PLACEHOLDER_RE.test(reason)) {
    console.error("Refusing spec-unlock: --reason must contain at least 5 non-whitespace characters without placeholders.");
    process.exit(1);
  }

  execFileSync(process.execPath, [path.join(root, "process", "scripts", "validate-openspec.mjs")], {
    cwd: root,
    stdio: "inherit",
  });

  const baseRef = resolveBaseRef(root);
  if (!baseRef) {
    console.error("Could not resolve base branch (origin/main or main) for spec-unlock.");
    process.exit(1);
  }
  const mergeBase = git(root, ["merge-base", baseRef, "HEAD"]);
  const gitDir = path.resolve(root, git(root, ["rev-parse", "--git-dir"]));
  const receiptPath = path.join(gitDir, "respire-spec-gate.json");
  const receipt = {
    schema: 1,
    mode: "bugfix",
    branch,
    merge_base: mergeBase,
    ref,
    reason,
    created_at: new Date().toISOString(),
  };
  fs.writeFileSync(receiptPath, JSON.stringify(receipt, null, 2) + "\n", "utf8");
  console.log(`Unlocked worktree '${branch}' for bounded internal bugfix (<= 5 modified product files, zero added/deleted product files).`);
  console.log(`Include in PR description:\n  No-Drift: internal-bugfix (${ref}: ${reason})`);
}

export function cmdSpecStatus({ root }) {
  const branch = git(root, ["rev-parse", "--abbrev-ref", "HEAD"]);
  const baseRef = resolveBaseRef(root);
  const mergeBase = baseRef ? git(root, ["merge-base", baseRef, "HEAD"]) : null;
  const hooksPath = (() => {
    try {
      return git(root, ["config", "--get", "core.hooksPath"]);
    } catch {
      return "(unset)";
    }
  })();
  const receipt = mergeBase ? loadUnlockReceipt(root, branch, mergeBase) : null;
  const sampleChecks = [
    ["runtime-http", "apps/runtime/crates/commands/src/runtime_http/v1/models.rs"],
    ["runtime-core", "apps/runtime/runtime/src/main.rs"],
    ["client2-ui", "apps/client2/internal/desktop/frontend/pages/models.js"],
    ["cli-surface", "apps/cli/cli/src/main.rs"],
  ];

  console.log("=== Respire Mode A Spec-First Gate Status ===");
  console.log(`Branch      : ${branch}`);
  console.log(`Base Ref    : ${baseRef || "(none)"}`);
  console.log(`Git Hooks   : ${hooksPath}`);
  console.log(`Bugfix Lock : ${receipt ? `ACTIVE (${receipt.ref}: ${receipt.reason})` : "none"}`);
  console.log("\nSurface Gate Status:");
  for (const [label, sample] of sampleChecks) {
    const verdict = evaluateSpecGate({ repoRoot: root, targetFiles: [sample], mode: "pre-write" });
    console.log(`  - ${label.padEnd(14)}: ${verdict.allowed ? "UNLOCKED" : "LOCKED  "} | ${verdict.reason}`);
  }
}
