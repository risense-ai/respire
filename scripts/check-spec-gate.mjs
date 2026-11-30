#!/usr/bin/env node
// Unified tool-agnostic Mode A Resource-First gate for pre-write hooks, git pre-commit, CI, and CLI checks.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { checkCommitOrdering, checkSyncAlignment } from './check-sync-alignment.mjs';
import {
  MAX_WAIVER_PRODUCT_FILES,
  classifyProductFile,
  collectCommitsSinglePass,
  isResourceTruthFile,
  isWaiverBlockingGovernanceFile,
  loadUnlockReceipt,
  normalizePath,
  parseNameStatusZ,
  triggeredRulesForFiles,
  verifySpecRefExists,
} from './sync-surfaces.mjs';

export { loadUnlockReceipt, verifySpecRefExists };

// Fail-closed MCP tool classification: only explicitly read-only tools skip path gating;
// any unrecognised or write-capable MCP tool has its path arguments inspected and gated.
const READ_ONLY_MCP_TOOLS = new Set([
  'find_symbol',
  'find_referencing_symbols',
  'find_implementations',
  'find_declaration',
  'get_symbols_overview',
  'get_diagnostics_for_file',
  'read_memory',
  'list_memories',
  'get_current_config',
  'initial_instructions',
  'onboarding',
  'activate_project',
  'read_file',
  'read_resource',
  'list_resources',
  'whoami',
  'docs',
  'search',
]);
const READ_ONLY_MCP_PREFIX = /^(?:get_|list_|search_|read_|find_|inspect_|lookup_|disassemble|resolve_|scan_|ntdoc_|intel_instr_|Stream|Prometheus|GetLatest|Search)/;
const RESOURCE_DIRS = ['openspec', 'contracts', 'prototypes', 'test-cases/fixtures/db', 'test-cases/fixtures/crypto'];
const baseRefCache = new Map();

function git(cwd, args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] });
}

function tryGit(cwd, args) {
  try {
    return { ok: true, out: git(cwd, args) };
  } catch (error) {
    return { ok: false, out: '', err: String(error.stderr || error.message || '').trim() };
  }
}

export function resolveBaseRef(cwd, explicitBase = null) {
  if (explicitBase) return explicitBase;
  const key = path.resolve(cwd);
  if (baseRefCache.has(key)) return baseRefCache.get(key);
  const refs = tryGit(cwd, ['for-each-ref', '--format=%(refname:short)', 'refs/remotes/origin/main', 'refs/heads/main', 'refs/remotes/origin/master', 'refs/heads/master']);
  const available = new Set(refs.ok ? refs.out.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) : []);
  let chosen = null;
  for (const candidate of ['origin/main', 'main', 'origin/master', 'master']) {
    if (available.has(candidate)) {
      chosen = candidate;
      break;
    }
  }
  baseRefCache.set(key, chosen);
  return chosen;
}

function hasValidMergeHead(repoRoot, gitDir, headSha) {
  const mergeHeadPath = path.join(gitDir, 'MERGE_HEAD');
  if (!existsSync(mergeHeadPath)) return false;
  const candidate = readFileSync(mergeHeadPath, 'utf8').trim().split(/\r?\n/)[0]?.trim() || '';
  if (!/^[a-f\d]{40}$/i.test(candidate) || candidate === headSha) return false;
  const check = tryGit(repoRoot, ['cat-file', '-t', candidate]);
  return check.ok && check.out.trim() === 'commit';
}

function loadOrComputeBranchCommits(repoRoot, gitDir, headSha, mergeBase, precomputedCommits = null) {
  if (Array.isArray(precomputedCommits)) return precomputedCommits;
  if (!mergeBase) return [];
  const cachePath = path.join(gitDir, 'respire-branch-state.json');
  if (headSha && existsSync(cachePath)) {
    try {
      const cached = JSON.parse(readFileSync(cachePath, 'utf8'));
      if (cached?.schema === 1 && cached.head === headSha && cached.merge_base === mergeBase && Array.isArray(cached.commits)) {
        return cached.commits;
      }
    } catch {
      // Ignore corrupt cache and recompute cleanly.
    }
  }
  const commits = collectCommitsSinglePass(repoRoot, mergeBase, headSha || 'HEAD');
  if (headSha && existsSync(gitDir)) {
    try {
      writeFileSync(cachePath, JSON.stringify({ schema: 1, head: headSha, merge_base: mergeBase, commits }), 'utf8');
    } catch {
      // Read-only gitDir is non-fatal.
    }
  }
  return commits;
}

export function collectBranchState(repoRoot, explicitBase = null, head = 'HEAD', { skipWorktreeStatus = false, precomputedCommits = null } = {}) {
  const revRes = tryGit(repoRoot, ['rev-parse', '--git-dir', head, '--abbrev-ref', 'HEAD']);
  if (!revRes.ok) {
    return { error: `gate failed closed: git rev-parse failed: ${revRes.err || 'unreadable repository or unborn HEAD'}` };
  }
  const revLines = revRes.out.trim().split(/\r?\n/);
  const gitDir = path.resolve(repoRoot, (revLines[0] || '').trim());
  const headSha = (revLines[1] || '').trim();
  const branch = (revLines[2] || '').trim();
  if (!branch || !/^[a-f\d]{40}$/i.test(headSha)) {
    return { error: 'gate failed closed: could not resolve active branch and HEAD commit.' };
  }

  const mergeInProgress = !skipWorktreeStatus && hasValidMergeHead(repoRoot, gitDir, headSha);
  const baseRef = resolveBaseRef(repoRoot, explicitBase);
  const mergeBaseRes = baseRef ? tryGit(repoRoot, ['merge-base', baseRef, headSha]) : { ok: false, out: '', err: 'no base ref resolved' };
  if (baseRef && !mergeBaseRes.ok) {
    return { error: `gate failed closed: git merge-base failed for '${baseRef}': ${mergeBaseRes.err}` };
  }
  const mergeBase = mergeBaseRes.ok ? mergeBaseRes.out.trim() : '';

  let commits;
  try {
    commits = loadOrComputeBranchCommits(repoRoot, gitDir, headSha, mergeBase, precomputedCommits);
  } catch (error) {
    return { error: `gate failed closed: could not inspect branch commits: ${error.message}` };
  }

  const committedResourceFiles = [];
  const committedProductFiles = new Set();
  for (const entry of commits) {
    for (const file of entry.changedFiles) {
      if (isResourceTruthFile(file)) committedResourceFiles.push(file);
      if (classifyProductFile(file)) committedProductFiles.add(file);
    }
    for (const file of entry.deletedFiles) {
      if (classifyProductFile(file)) committedProductFiles.add(file);
    }
  }

  const dirtyResourceFiles = [];
  const unstagedResourceFiles = [];
  if (!skipWorktreeStatus) {
    const dirtyStatus = tryGit(repoRoot, ['status', '--porcelain', '-z', '--', ...RESOURCE_DIRS]);
    if (!dirtyStatus.ok) {
      return { error: `gate failed closed: git status failed: ${dirtyStatus.err || 'corrupt or locked index'}` };
    }
    if (dirtyStatus.out) {
      const entries = dirtyStatus.out.split('\0');
      for (let i = 0; i < entries.length; i += 1) {
        const entry = entries[i];
        if (!entry || entry.length < 4) continue;
        const x = entry[0];
        const y = entry[1];
        const rel = normalizePath(entry.slice(3));
        if (x === 'R' || x === 'C') i += 1;
        if (!isResourceTruthFile(rel)) continue;
        dirtyResourceFiles.push(rel);
        if (y !== ' ') unstagedResourceFiles.push(rel);
      }
    }
  }

  const receipt = (!skipWorktreeStatus && mergeBase) ? loadUnlockReceipt(repoRoot, branch, mergeBase, gitDir) : null;
  return {
    error: null,
    gitDir,
    branch,
    headSha,
    mergeInProgress,
    baseRef,
    mergeBase,
    commits,
    committedResourceFiles,
    committedProductFiles,
    dirtyResourceFiles,
    unstagedResourceFiles,
    receipt,
  };
}

export function evaluateSpecGate({
  repoRoot,
  targetFiles = [],
  stagedAdded = [],
  stagedDeleted = [],
  stagedAll = [],
  mode = 'pre-write',
  baseRef = null,
  head = 'HEAD',
  branchState = null,
}) {
  const normTargets = [...new Set(targetFiles.filter(Boolean).map(normalizePath))];
  const governedTargets = normTargets.filter((file) => Boolean(classifyProductFile(file)));
  if (governedTargets.length === 0) {
    return { allowed: true, reason: 'No governed apps/ product files targeted.', triggeredRules: [] };
  }

  const triggered = triggeredRulesForFiles(governedTargets);
  const triggeredIds = triggered.map((r) => r.id);
  const state = branchState || collectBranchState(repoRoot, baseRef, head, { skipWorktreeStatus: mode === 'ci-range' });

  if (state.error) {
    return { allowed: false, triggeredRules: triggeredIds, reason: state.error };
  }

  if (mode === 'pre-commit' && state.mergeInProgress) {
    return {
      allowed: true,
      triggeredRules: triggeredIds,
      mode: 'merge-commit',
      reason: 'Allowed: verified git merge in progress (valid MERGE_HEAD commit).',
    };
  }

  if (mode !== 'ci-range' && (state.branch === 'main' || state.branch === 'master')) {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Refusing product ${mode} on protected branch '${state.branch}'. Create an isolated worktree under ../.worktrees/<task>/respire first (emergency escape: git commit --no-verify).`,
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
    if (state.unstagedResourceFiles.length > 0) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: `Unstaged Resource edits detected (${state.unstagedResourceFiles.slice(0, 3).join(', ')}). Validate and commit Resource changes BEFORE committing apps/.`,
      };
    }
  } else if (mode === 'pre-write' && state.dirtyResourceFiles.length > 0) {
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

function isReadOnlyMcpTool(mcpTool) {
  return Boolean(mcpTool) && (READ_ONLY_MCP_TOOLS.has(mcpTool) || READ_ONLY_MCP_PREFIX.test(mcpTool));
}

export function extractHookTargetPaths(payload, repoRoot) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || payload?.tool_input || payload?.args || {};
  const cwd = payload?.cwd ? path.resolve(payload.cwd) : repoRoot;
  const rawPaths = [];

  const collectFromObject = (obj) => {
    if (!obj || typeof obj !== 'object') return;
    for (const key of ['Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path', 'relativePath', 'FilePath', 'filename']) {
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
    if (isReadOnlyMcpTool(mcpTool)) return [];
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
  const isHookStdin = args.includes('--hook-stdin');
  const getOpt = (flag) => {
    const idx = args.indexOf(flag);
    return idx >= 0 && args[idx + 1] && !args[idx + 1].startsWith('--') ? args[idx + 1] : null;
  };
  const baseRef = getOpt('--base');
  const head = getOpt('--head') || 'HEAD';
  const prBodyFile = getOpt('--pr-body-file');

  if (isHookStdin) {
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
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: targets, mode: 'pre-write', baseRef, head });
    console.log(JSON.stringify(verdict.allowed ? { decision: 'allow' } : { decision: 'deny', reason: verdict.reason }));
    return 0;
  }

  if (args.includes('--staged')) {
    const raw = git(repoRoot, ['diff', '--cached', '--name-status', '-z', '--no-renames']);
    const { changedFiles, addedFiles, deletedFiles } = parseNameStatusZ(raw);
    const allStaged = [...new Set([...changedFiles, ...deletedFiles])];
    const verdict = evaluateSpecGate({
      repoRoot,
      targetFiles: allStaged,
      stagedAdded: addedFiles,
      stagedDeleted: deletedFiles,
      stagedAll: allStaged,
      mode: 'pre-commit',
      baseRef,
      head,
    });
    if (!verdict.allowed) {
      console.error(`Spec gate (pre-commit): ${verdict.reason}`);
      return 1;
    }
    console.log(`Spec gate (pre-commit) passed: ${verdict.reason}`);
    return 0;
  }

  if (args.includes('--ci-range')) {
    if (!baseRef) {
      console.error('Spec gate (--ci-range) requires --base <sha>.');
      return 1;
    }
    const mergeBase = git(repoRoot, ['merge-base', baseRef, head]).trim();
    const diffRaw = git(repoRoot, ['diff', '--name-status', '-z', '--no-renames', mergeBase, head, '--']);
    const { changedFiles, addedFiles, deletedFiles } = parseNameStatusZ(diffRaw);
    const allChanged = [...new Set([...changedFiles, ...deletedFiles])];
    const governedChanged = allChanged.filter((file) => Boolean(classifyProductFile(file)));
    if (governedChanged.length === 0) {
      console.log('Spec gate (ci-range) passed: No governed apps/ product files targeted.');
      return 0;
    }

    const commits = collectCommitsSinglePass(repoRoot, mergeBase, head);
    const prBody = prBodyFile && existsSync(prBodyFile) ? readFileSync(prBodyFile, 'utf8') : '';
    if (prBody) {
      const syncCheck = checkSyncAlignment({
        changedFiles, addedFiles, deletedFiles, prBody, repoRoot, baseRef: mergeBase, commits,
      });
      if (syncCheck.waived) {
        console.log(`Spec gate (ci-range) passed via bounded internal-bugfix waiver (${syncCheck.triggeredRules.join(', ')}).`);
        return 0;
      }
      if (!syncCheck.ok && /No-Drift:/i.test(prBody)) {
        for (const v of syncCheck.violations) console.error(`Spec gate (ci-range): ${v}`);
        return 1;
      }
    }
    const branchState = collectBranchState(repoRoot, mergeBase, head, { skipWorktreeStatus: true, precomputedCommits: commits });
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: governedChanged, mode: 'ci-range', baseRef: mergeBase, head, branchState });
    if (!verdict.allowed) {
      console.error(`Spec gate (ci-range): ${verdict.reason}`);
      return 1;
    }
    console.log(`Spec gate (ci-range) passed: ${verdict.reason}`);
    return 0;
  }

  const filesIdx = args.indexOf('--files');
  if (filesIdx >= 0) {
    const files = [];
    for (let i = filesIdx + 1; i < args.length && !args[i].startsWith('--'); i += 1) {
      files.push(args[i]);
    }
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: files, mode: 'pre-write', baseRef, head });
    if (!verdict.allowed) {
      console.error(`Spec gate: ${verdict.reason}`);
      return 1;
    }
    console.log(`Spec gate passed: ${verdict.reason}`);
    return 0;
  }

  console.error('Usage: node scripts/check-spec-gate.mjs (--staged | --hook-stdin | --ci-range --base <sha> | --files <p...>) [--base <ref>] [--head <ref>] [--pr-body-file <path>]');
  return 1;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const cliArgs = process.argv.slice(2);
  try {
    process.exitCode = main(cliArgs);
  } catch (error) {
    if (cliArgs.includes('--hook-stdin')) {
      console.log(JSON.stringify({ decision: 'deny', reason: `Spec gate failed closed: ${error.message}` }));
      process.exitCode = 0;
    } else {
      console.error(`Spec gate error: ${error.message}`);
      process.exitCode = 1;
    }
  }
}
