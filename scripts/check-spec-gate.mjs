#!/usr/bin/env node
// Unified tool-agnostic Mode A Resource-First gate for pre-write hooks, git pre-commit, and CLI checks.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { checkCommitOrdering } from './check-sync-alignment.mjs';
import {
  MAX_WAIVER_PRODUCT_FILES,
  SPEC_ANCHOR_RE,
  classifyProductFile,
  isResourceTruthFile,
  isWaiverBlockingGovernanceFile,
  normalizePath,
  triggeredRulesForFiles,
} from './sync-surfaces.mjs';

const PLACEHOLDER_RE = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
const WRITE_MCP_TOOLS = new Set([
  'replace_content',
  'replace_in_files',
  'replace_symbol_body',
  'insert_after_symbol',
  'insert_before_symbol',
  'rename_symbol',
  'safe_delete_symbol',
  'write_file',
  'edit_file',
]);

function git(cwd, args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] });
}

function tryGit(cwd, args) {
  try {
    return { ok: true, out: git(cwd, args) };
  } catch (error) {
    return { ok: false, out: '', err: String(error.stderr || error.message || '') };
  }
}

export function resolveBaseRef(cwd, explicitBase = null) {
  if (explicitBase) return explicitBase;
  for (const candidate of ['origin/main', 'main', 'origin/master', 'master']) {
    if (tryGit(cwd, ['rev-parse', '--verify', '--quiet', `${candidate}^{commit}`]).ok) {
      return candidate;
    }
  }
  return null;
}

function parseNameStatus(raw) {
  const entries = raw.split('\0');
  const changedFiles = [];
  const addedFiles = [];
  const deletedFiles = [];
  for (let index = 0; index < entries.length; index += 2) {
    const [status, file] = [entries[index], entries[index + 1]];
    if (!status || !file) continue;
    const norm = normalizePath(file);
    if (status === 'D') deletedFiles.push(norm);
    else if (status === 'A') {
      changedFiles.push(norm);
      addedFiles.push(norm);
    } else {
      changedFiles.push(norm);
    }
  }
  return { changedFiles, addedFiles, deletedFiles };
}

export function verifySpecRefExists(repoRoot, ref) {
  if (!ref || !SPEC_ANCHOR_RE.test(ref)) return false;
  if (ref.startsWith('openspec/specs/')) {
    return existsSync(path.join(repoRoot, ref));
  }
  if (/^L-\d{3}$/.test(ref)) {
    const lessonsPath = path.join(repoRoot, 'LESSONS.md');
    return existsSync(lessonsPath) && new RegExp(`^###\\s+${ref}\\b`, 'm').test(readFileSync(lessonsPath, 'utf8'));
  }
  if (/^REQ-[A-Z]+-\d{3}$/.test(ref)) {
    const invPath = path.join(repoRoot, 'openspec', 'feature-inventory.json');
    if (existsSync(invPath)) {
      try {
        const inv = JSON.parse(readFileSync(invPath, 'utf8'));
        if (inv?.requirements && Object.prototype.hasOwnProperty.call(inv.requirements, ref)) return true;
      } catch {
        return false;
      }
    }
    const specsDir = path.join(repoRoot, 'openspec', 'specs');
    if (existsSync(specsDir)) {
      for (const entry of readdirSync(specsDir, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue;
        const specFile = path.join(specsDir, entry.name, 'spec.md');
        if (existsSync(specFile) && readFileSync(specFile, 'utf8').includes(`[${ref}]`)) return true;
      }
    }
  }
  return false;
}

export function loadUnlockReceipt(repoRoot, branch, mergeBase) {
  const gitDirRes = tryGit(repoRoot, ['rev-parse', '--git-dir']);
  if (!gitDirRes.ok) return null;
  const gitDir = path.resolve(repoRoot, gitDirRes.out.trim());
  const receiptPath = path.join(gitDir, 'respire-spec-gate.json');
  if (!existsSync(receiptPath)) return null;
  try {
    const receipt = JSON.parse(readFileSync(receiptPath, 'utf8'));
    if (receipt?.schema !== 1 || receipt?.mode !== 'bugfix') return null;
    if (receipt.branch !== branch || receipt.merge_base !== mergeBase) return null;
    const reason = String(receipt.reason || '').trim();
    if (reason.replace(/\s+/g, '').length < 5 || PLACEHOLDER_RE.test(reason)) return null;
    if (!verifySpecRefExists(repoRoot, String(receipt.ref || ''))) return null;
    return receipt;
  } catch {
    return null;
  }
}

function collectBranchState(repoRoot, explicitBase = null) {
  const branchRes = tryGit(repoRoot, ['rev-parse', '--abbrev-ref', 'HEAD']);
  const branch = branchRes.ok ? branchRes.out.trim() : '';
  const baseRef = resolveBaseRef(repoRoot, explicitBase);
  const mergeBaseRes = baseRef ? tryGit(repoRoot, ['merge-base', baseRef, 'HEAD']) : { ok: false, out: '' };
  const mergeBase = mergeBaseRes.ok ? mergeBaseRes.out.trim() : '';

  const commits = [];
  const committedResourceFiles = [];
  const committedProductFiles = new Set();
  if (mergeBase) {
    const shas = git(repoRoot, ['rev-list', '--reverse', `${mergeBase}..HEAD`])
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
    for (const sha of shas) {
      const raw = git(repoRoot, [
        'diff-tree', '--no-commit-id', '--name-status', '-r', '-m', '--first-parent', '-z', '--no-renames', sha,
      ]);
      const parsed = parseNameStatus(raw);
      commits.push({ sha: sha.slice(0, 12), ...parsed });
      for (const file of parsed.changedFiles) {
        if (isResourceTruthFile(file)) committedResourceFiles.push(file);
        if (classifyProductFile(file)) committedProductFiles.add(file);
      }
      for (const file of parsed.deletedFiles) {
        if (classifyProductFile(file)) committedProductFiles.add(file);
      }
    }
  }

  const dirtyStatus = tryGit(repoRoot, ['status', '--porcelain', '-z']);
  const dirtyResourceFiles = [];
  if (dirtyStatus.ok && dirtyStatus.out) {
    for (const entry of dirtyStatus.out.split('\0')) {
      if (!entry || entry.length < 4) continue;
      const rel = normalizePath(entry.slice(3));
      if (isResourceTruthFile(rel)) dirtyResourceFiles.push(rel);
    }
  }

  const receipt = mergeBase ? loadUnlockReceipt(repoRoot, branch, mergeBase) : null;
  return { branch, baseRef, mergeBase, commits, committedResourceFiles, committedProductFiles, dirtyResourceFiles, receipt };
}

export function evaluateSpecGate({
  repoRoot,
  targetFiles = [],
  stagedAdded = [],
  stagedDeleted = [],
  stagedAll = [],
  mode = 'pre-write',
  baseRef = null,
}) {
  const normTargets = [...new Set(targetFiles.filter(Boolean).map(normalizePath))];
  const governedTargets = normTargets.filter((file) => Boolean(classifyProductFile(file)));
  if (governedTargets.length === 0) {
    return { allowed: true, reason: 'No governed apps/ product files targeted.', triggeredRules: [] };
  }

  const triggered = triggeredRulesForFiles(governedTargets);
  const triggeredIds = triggered.map((r) => r.id);
  const state = collectBranchState(repoRoot, baseRef);

  if (state.branch === 'main' || state.branch === 'master') {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Refusing product ${mode} on protected branch '${state.branch}'. Create an isolated worktree under ../.worktrees/<task>/respire first.`,
    };
  }

  const stagedNorm = stagedAll.map(normalizePath);
  const stagedAddedGov = stagedAdded.map(normalizePath).filter((f) => Boolean(classifyProductFile(f)));
  const stagedDeletedGov = stagedDeleted.map(normalizePath).filter((f) => Boolean(classifyProductFile(f)));
  const stagedGovBlockers = stagedNorm.filter(isWaiverBlockingGovernanceFile);

  if (state.receipt) {
    if (stagedAddedGov.length > 0 || stagedDeletedGov.length > 0) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: `Bugfix spec-unlock (${state.receipt.ref}) cannot add or delete governed product files. Commit Resource updates first instead.`,
      };
    }
    if (stagedGovBlockers.length > 0 || state.dirtyResourceFiles.length > 0) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: `Bugfix spec-unlock (${state.receipt.ref}) cannot be combined with Resource edits. Commit Resource updates first (Mode A) instead.`,
      };
    }
    const unionProducts = new Set([...state.committedProductFiles, ...governedTargets]);
    if (unionProducts.size > MAX_WAIVER_PRODUCT_FILES) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: `Bugfix spec-unlock (${state.receipt.ref}) exceeds max ${MAX_WAIVER_PRODUCT_FILES} modified product files (${unionProducts.size}). Update and commit Resource first.`,
      };
    }
    return {
      allowed: true,
      triggeredRules: triggeredIds,
      mode: 'bugfix-unlock',
      reason: `Allowed via verified bugfix spec-unlock (${state.receipt.ref}).`,
    };
  }

  if (mode === 'pre-commit') {
    const stagedResource = stagedNorm.filter(isResourceTruthFile);
    if (state.committedResourceFiles.length === 0 && stagedResource.length > 0) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: 'Mode A violation: staged commit mixes initial Resource updates with apps/ product code. Unstage apps/ and commit Resource files FIRST.',
      };
    }
  } else if (state.dirtyResourceFiles.length > 0) {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Uncommitted Resource edits detected (${state.dirtyResourceFiles.slice(0, 3).join(', ')}). Validate (node process/scripts/validate-openspec.mjs) and commit Resource changes BEFORE editing apps/.`,
    };
  }

  const order = checkCommitOrdering(state.commits);
  if (!order.ok) {
    return { allowed: false, triggeredRules: triggeredIds, reason: order.violations[0] };
  }

  const missing = triggered.filter((rule) => !rule.satisfiedBy(state.committedResourceFiles));
  if (missing.length > 0) {
    const details = missing.map((r) => `${r.id} requires committed ${r.supportPaths}`).join('; ');
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Mode A Resource-First gate BLOCKED ${mode} for ${governedTargets[0]}: ${details}. Run "node process/scripts/respire-process.mjs spec-check --files ${governedTargets[0]}", update & commit Resource FIRST, or run "node process/scripts/respire-process.mjs spec-unlock --bugfix --ref <REQ-ID> --reason \"...\"" for verified internal bugfixes.`,
    };
  }

  return {
    allowed: true,
    triggeredRules: triggeredIds,
    mode: 'resource-first',
    reason: `Allowed: prior Resource commit(s) satisfy ${triggeredIds.join(', ')}.`,
  };
}

export function extractHookTargetPaths(payload, repoRoot) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || payload?.tool_input || payload?.args || {};
  const cwd = payload?.cwd ? path.resolve(payload.cwd) : repoRoot;
  const rawPaths = [];

  const collectFromObject = (obj) => {
    if (!obj || typeof obj !== 'object') return;
    for (const key of ['Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path', 'relativePath', 'FilePath']) {
      if (typeof obj[key] === 'string' && obj[key].trim()) rawPaths.push(obj[key].trim());
    }
    for (const key of ['paths', 'files', 'file_paths', 'target_files']) {
      if (Array.isArray(obj[key])) {
        for (const item of obj[key]) {
          if (typeof item === 'string' && item.trim()) rawPaths.push(item.trim());
        }
      }
    }
  };

  if (toolName === 'call_mcp_tool') {
    const mcpTool = String(args.ToolName || args.tool_name || '');
    if (!WRITE_MCP_TOOLS.has(mcpTool)) return [];
    collectFromObject(args.Arguments || args.arguments);
  } else {
    collectFromObject(args);
  }

  const repoResolved = path.resolve(repoRoot);
  const relPaths = [];
  for (const raw of rawPaths) {
    const abs = path.isAbsolute(raw) ? path.resolve(raw) : path.resolve(cwd, raw);
    const rel = path.relative(repoResolved, abs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) continue;
    relPaths.push(normalizePath(rel));
  }
  return [...new Set(relPaths)];
}

function main(args) {
  const repoRoot = process.cwd();
  const baseIdx = args.indexOf('--base');
  const baseRef = baseIdx >= 0 ? args[baseIdx + 1] : null;

  if (args.includes('--hook-stdin')) {
    const raw = readFileSync(0, 'utf8').trim();
    if (!raw) {
      console.log(JSON.stringify({ decision: 'allow' }));
      return 0;
    }
    let payload;
    try {
      payload = JSON.parse(raw);
    } catch {
      console.log(JSON.stringify({ decision: 'deny', reason: 'Spec gate failed closed: malformed hook JSON payload.' }));
      return 0;
    }
    const targets = extractHookTargetPaths(payload, repoRoot);
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: targets, mode: 'pre-write', baseRef });
    if (verdict.allowed) {
      console.log(JSON.stringify({ decision: 'allow' }));
    } else {
      console.log(JSON.stringify({ decision: 'deny', reason: verdict.reason }));
    }
    return 0;
  }

  if (args.includes('--staged')) {
    const raw = git(repoRoot, ['diff', '--cached', '--name-status', '-z', '--no-renames']);
    const { changedFiles, addedFiles, deletedFiles } = parseNameStatus(raw);
    const allStaged = [...new Set([...changedFiles, ...deletedFiles])];
    const verdict = evaluateSpecGate({
      repoRoot,
      targetFiles: allStaged,
      stagedAdded: addedFiles,
      stagedDeleted: deletedFiles,
      stagedAll: allStaged,
      mode: 'pre-commit',
      baseRef,
    });
    if (!verdict.allowed) {
      console.error(`Spec gate (pre-commit): ${verdict.reason}`);
      return 1;
    }
    console.log(`Spec gate (pre-commit) passed: ${verdict.reason}`);
    return 0;
  }

  const filesIdx = args.indexOf('--files');
  if (filesIdx >= 0) {
    const files = [];
    for (let i = filesIdx + 1; i < args.length && !args[i].startsWith('--'); i += 1) {
      files.push(args[i]);
    }
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: files, mode: 'pre-write', baseRef });
    if (!verdict.allowed) {
      console.error(`Spec gate: ${verdict.reason}`);
      return 1;
    }
    console.log(`Spec gate passed: ${verdict.reason}`);
    return 0;
  }

  console.error('Usage: node scripts/check-spec-gate.mjs (--staged | --hook-stdin | --files <p...>) [--base <ref>]');
  return 1;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`Spec gate error: ${error.message}`);
    process.exitCode = 1;
  }
}
