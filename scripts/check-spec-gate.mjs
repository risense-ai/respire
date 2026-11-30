#!/usr/bin/env node
// Unified tool-agnostic Mode A Resource-First gate for pre-write hooks, git pre-commit, CI, and CLI checks.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { checkCommitOrdering, checkSyncAlignment } from './check-sync-alignment.mjs';
import {
  MAX_WAIVER_PRODUCT_FILES,
  classifyProductFile,
  collectCommitsSinglePass,
  isModeAResourceFile,
  isWaiverBlockingGovernanceFile,
  loadUnlockReceipt,
  normalizePath,
  parseNameStatusZ,
  triggeredRulesForFiles,
  verifySpecRefExists,
} from './sync-surfaces.mjs';

export { loadUnlockReceipt, verifySpecRefExists };

// Fail-closed tool classification: ONLY explicitly enumerated read-only tools skip gating.
// Any other tool (top-level or MCP) is treated as write-capable and fails closed on
// unverifiable, truncated, or apps/ directory targets.
const READ_ONLY_TOOLS = new Set([
  'find_symbol', 'find_referencing_symbols', 'find_implementations', 'find_declaration',
  'get_symbols_overview', 'get_diagnostics_for_file', 'read_memory', 'list_memories',
  'get_current_config', 'initial_instructions', 'onboarding', 'activate_project',
  'read_file', 'read_resource', 'list_resources', 'search_web', 'whoami', 'docs', 'search',
]);
const DIRECT_FILE_TOOLS = new Set([
  'write_file', 'edit_file', 'write_to_file', 'replace_file_content',
  'multi_replace_file_content', 'Write', 'Edit', 'MultiEdit',
]);
const MAX_WALK_DEPTH = 16;
const PATH_STRING_KEYS = new Set([
  'Path', 'path', 'TargetFile', 'targetFile', 'file_path', 'filePath', 'relative_path',
  'relativePath', 'FilePath', 'filename', 'file', 'old_path', 'new_path', 'oldPath',
  'newPath', 'source', 'destination', 'src', 'dst', 'from', 'to', 'target', 'dir', 'directory',
]);
const PATH_ARRAY_KEYS = new Set(['paths', 'files', 'file_paths', 'target_files']);
const EMBEDDED_REPO_PATH_RE = /(?:^|[\s"'`(:=,+/-])((?:apps\/(?:core|runtime|cli|client2)(?:\/[^\s"'`<>|;,)]+)?|(?:openspec|contracts|prototypes|test-cases\/fixtures\/(?:db|crypto))\/[^\s"'`<>|;,)]+))/g;
const EXEMPT_APP_SUBDIR_RE = /^apps\/(?:core|runtime|cli|client2)\/(?:docs|scripts|vendor|third-party|examples|fixtures|build|npm|connectors|test-cases|test-support|contracts|\.cargo)(?:\/|$)/;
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

export function collectBranchState(
  repoRoot,
  explicitBase = null,
  head = 'HEAD',
  { skipWorktreeStatus = false, precomputedCommits = null, knownMergeBase = null } = {},
) {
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
  const baseRef = knownMergeBase || resolveBaseRef(repoRoot, explicitBase);
  let mergeBase = '';
  if (knownMergeBase && /^[a-f\d]{40}$/i.test(knownMergeBase)) {
    mergeBase = knownMergeBase;
  } else if (baseRef) {
    const mergeBaseRes = tryGit(repoRoot, ['merge-base', baseRef, headSha]);
    if (!mergeBaseRes.ok) {
      return { error: `gate failed closed: git merge-base failed for '${baseRef}': ${mergeBaseRes.err}` };
    }
    mergeBase = mergeBaseRes.out.trim();
  }

  // Always derive commits directly from Git's immutable object database (no writable cache file).
  let commits;
  try {
    commits = Array.isArray(precomputedCommits)
      ? precomputedCommits
      : (mergeBase ? collectCommitsSinglePass(repoRoot, mergeBase, headSha) : []);
  } catch (error) {
    return { error: `gate failed closed: could not inspect branch commits: ${error.message}` };
  }

  const committedResourceFiles = [];
  const committedProductFiles = new Set();
  for (const entry of commits) {
    for (const file of entry.changedFiles) {
      if (isModeAResourceFile(file)) committedResourceFiles.push(file);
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
        if (!isModeAResourceFile(rel)) continue;
        dirtyResourceFiles.push(rel);
        if (y !== ' ') unstagedResourceFiles.push(rel);
      }
    }

    // Fail closed if --assume-unchanged (lowercase tag) or --skip-worktree ('S') hides Resource edits.
    const lsFlags = tryGit(repoRoot, ['ls-files', '-v', '-z', '--', ...RESOURCE_DIRS]);
    if (!lsFlags.ok) {
      return { error: `gate failed closed: git ls-files failed: ${lsFlags.err}` };
    }
    if (lsFlags.out) {
      for (const entry of lsFlags.out.split('\0')) {
        if (!entry || entry.length < 3) continue;
        const tag = entry[0];
        const rel = normalizePath(entry.slice(2));
        if ((tag === 'S' || (tag >= 'a' && tag <= 'z')) && isModeAResourceFile(rel)) {
          return {
            error: `gate failed closed: Resource file '${rel}' has index flag '${tag}' (assume-unchanged/skip-worktree); clear it before editing apps/.`,
          };
        }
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
    const stagedResource = stagedNorm.filter(isModeAResourceFile);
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

function collectEmbeddedPaths(str, out) {
  const normalized = str.replaceAll('\\', '/');
  for (const match of normalized.matchAll(EMBEDDED_REPO_PATH_RE)) {
    const candidate = match[1].replace(/[.,;:!?'"`]+$/, '');
    if (candidate) out.push(candidate);
  }
}

function walkArgumentPaths(value, out, state, depth = 0) {
  if (value == null) return;
  if (depth > MAX_WALK_DEPTH) {
    state.truncated = true;
    return;
  }
  if (typeof value === 'string') {
    collectEmbeddedPaths(value, out);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) walkArgumentPaths(item, out, state, depth + 1);
    return;
  }
  if (typeof value === 'object') {
    const dirBase = typeof value.path === 'string' ? value.path.trim()
      : (typeof value.dir === 'string' ? value.dir.trim()
        : (typeof value.directory === 'string' ? value.directory.trim() : ''));
    const childName = typeof value.name === 'string' ? value.name.trim()
      : (typeof value.filename === 'string' ? value.filename.trim() : '');
    if (dirBase && childName && !path.isAbsolute(childName)) {
      out.push(`${dirBase.replace(/[/\\]+$/, '')}/${childName}`);
    }
    for (const [key, val] of Object.entries(value)) {
      if (PATH_STRING_KEYS.has(key) && typeof val === 'string' && val.trim()) {
        out.push(val.trim());
      } else if (PATH_ARRAY_KEYS.has(key) && Array.isArray(val)) {
        for (const item of val) {
          if (typeof item === 'string' && item.trim()) out.push(item.trim());
        }
      }
      walkArgumentPaths(val, out, state, depth + 1);
    }
  }
}

function isAmbiguousAppDirectory(rel, abs) {
  const norm = normalizePath(rel).replace(/\/+$/, '');
  if (!/^apps\/(?:core|runtime|cli|client2)(?:\/|$)/.test(norm)) return false;
  if (EXEMPT_APP_SUBDIR_RE.test(norm)) return false;
  if (existsSync(abs)) {
    try {
      if (statSync(abs).isDirectory()) return true;
    } catch {
      return true;
    }
  }
  const base = path.posix.basename(norm);
  return !base.includes('.');
}

export function extractHookTargetInfo(payload, repoRoot) {
  const toolCall = payload?.toolCall || payload?.tool_call || {};
  const toolName = String(toolCall.name || payload?.tool_name || payload?.toolName || '');
  const args = toolCall.args || toolCall.arguments || toolCall.input
    || payload?.tool_input || payload?.args || payload?.arguments || payload?.input || {};
  const cwd = payload?.cwd ? path.resolve(payload.cwd) : repoRoot;
  const rawPaths = [];
  const walkState = { truncated: false };
  const isMcp = toolName === 'call_mcp_tool';
  const effectiveTool = isMcp ? String(args.ToolName || args.tool_name || args.tool || 'call_mcp_tool') : (toolName || 'unknown_tool');

  if (READ_ONLY_TOOLS.has(effectiveTool)) {
    return { targets: [], unverifiableReason: null };
  }

  const scanRoot = isMcp ? (args.Arguments || args.arguments || args.input || args) : args;
  walkArgumentPaths(scanRoot, rawPaths, walkState, 0);

  if (walkState.truncated) {
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: argument nesting exceeded depth limit (${MAX_WALK_DEPTH}) for '${effectiveTool}'.`,
    };
  }

  const repoResolved = path.resolve(repoRoot);
  const relPaths = [];
  let hasExternalFile = false;
  let ambiguousDir = null;

  for (const raw of rawPaths) {
    const abs = path.isAbsolute(raw) ? path.resolve(raw) : path.resolve(cwd, raw);
    const rel = path.relative(repoResolved, abs);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      if (DIRECT_FILE_TOOLS.has(effectiveTool) && path.basename(raw).includes('.')) {
        hasExternalFile = true;
      }
      continue;
    }
    const norm = normalizePath(rel);
    if (isAmbiguousAppDirectory(norm, abs)) {
      ambiguousDir = norm;
    }
    relPaths.push(norm);
  }

  const targets = [...new Set(relPaths)];
  if (ambiguousDir && !targets.some((file) => Boolean(classifyProductFile(file)))) {
    return {
      targets,
      unverifiableReason: `Spec gate failed closed: directory or ambiguous write target under apps/ ('${ambiguousDir}') for '${effectiveTool}'.`,
    };
  }
  if (targets.length === 0) {
    if (DIRECT_FILE_TOOLS.has(effectiveTool) && hasExternalFile) {
      return { targets: [], unverifiableReason: null };
    }
    return {
      targets: [],
      unverifiableReason: `Spec gate failed closed: unverifiable write target for '${effectiveTool}'. Pass explicit repo file paths or use a path-addressable file tool.`,
    };
  }
  return { targets, unverifiableReason: null };
}

export function extractHookTargetPaths(payload, repoRoot) {
  return extractHookTargetInfo(payload, repoRoot).targets;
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
    const { targets, unverifiableReason } = extractHookTargetInfo(payload, repoRoot);
    if (unverifiableReason) {
      console.log(JSON.stringify({ decision: 'deny', reason: unverifiableReason }));
      return 0;
    }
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
    const prBody = prBodyFile ? readFileSync(prBodyFile, 'utf8') : '';
    const syncCheck = checkSyncAlignment({
      changedFiles, addedFiles, deletedFiles, prBody, repoRoot, baseRef: mergeBase, commits,
    });
    if (syncCheck.waived) {
      console.log(`Spec gate (ci-range) passed via bounded internal-bugfix waiver (${syncCheck.triggeredRules.join(', ')}).`);
      return 0;
    }
    if (!syncCheck.ok) {
      for (const v of syncCheck.violations) console.error(`Spec gate (ci-range): ${v}`);
      return 1;
    }
    const branchState = collectBranchState(repoRoot, mergeBase, head, {
      skipWorktreeStatus: true, precomputedCommits: commits, knownMergeBase: mergeBase,
    });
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
