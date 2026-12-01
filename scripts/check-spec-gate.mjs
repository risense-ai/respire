#!/usr/bin/env node
// Unified tool-agnostic Mode A Resource-First gate for pre-write hooks, git pre-commit, CI, and CLI checks.

import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { extractHookTargetInfo, extractHookTargetPaths, isReadOnlyToolPayload } from './spec-gate-hook.mjs';
import {
  APP_PATHSPECS,
  MAX_WAIVER_PRODUCT_FILES,
  RESOURCE_PATHSPECS,
  classifyProductFile,
  formatUnregisteredAppReason,
  gitRunChecked,
  governedProductTargets,
  inspectBranchHistory,
  isModeAResourceFile,
  isWaiverBlockingGovernanceFile,
  loadUnlockReceipt,
  normalizePath,
  parseNameStatusZ,
  ruleSatisfiedBy,
  triggeredRulesForFiles,
  unregisteredProductTargets,
  verifySpecRefExists,
} from './sync-surfaces.mjs';

export { extractHookTargetInfo, extractHookTargetPaths, loadUnlockReceipt, verifySpecRefExists };

const baseRefCache = new Map();

function git(cwd, args) {
  return gitRunChecked(cwd, args);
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
  { skipWorktreeStatus = false, precomputedHistory = null, knownMergeBase = null, precomputedRepoRev = null } = {},
) {
  let gitDir;
  let headSha;
  let branch;
  if (precomputedRepoRev) {
    ({ gitDir, headSha, branch } = precomputedRepoRev);
  } else {
    const revRes = tryGit(repoRoot, ['rev-parse', '--git-dir', head, '--abbrev-ref', 'HEAD']);
    if (!revRes.ok) {
      return { error: `gate failed closed: git rev-parse failed: ${revRes.err || 'unreadable repository or unborn HEAD'}` };
    }
    const revLines = revRes.out.trim().split(/\r?\n/);
    gitDir = path.resolve(repoRoot, (revLines[0] || '').trim());
    headSha = (revLines[1] || '').trim();
    branch = (revLines[2] || '').trim();
  }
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

  // Lazily inspect commit history only when ordering/committed-Resource checks actually run
  // (skipped for bugfix unlock receipts and dirty-Resource short-circuits).
  let cachedHistory = precomputedHistory;
  const getHistory = () => {
    if (cachedHistory) return cachedHistory;
    if (!mergeBase) {
      cachedHistory = { committedResourceFiles: [], order: { ok: true, violations: [], firstResourceCommit: null, firstProductCommit: null } };
      return cachedHistory;
    }
    cachedHistory = inspectBranchHistory(repoRoot, mergeBase, headSha);
    return cachedHistory;
  };

  const dirtyResourceFiles = [];
  const unstagedResourceFiles = [];
  if (!skipWorktreeStatus) {
    const dirtyStatus = tryGit(repoRoot, ['status', '--porcelain', '-z', '--', ...RESOURCE_PATHSPECS]);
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
    const lsFlags = tryGit(repoRoot, ['ls-files', '-v', '-z', '--', ...RESOURCE_PATHSPECS]);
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
  const committedProductFiles = new Set();
  if (receipt && mergeBase) {
    const prodDiff = tryGit(repoRoot, ['diff', '--name-status', '-z', '--no-renames', mergeBase, headSha, '--', ...APP_PATHSPECS]);
    if (!prodDiff.ok) {
      return { error: `gate failed closed: git diff failed: ${prodDiff.err}` };
    }
    const parsed = parseNameStatusZ(prodDiff.out);
    for (const file of [...parsed.changedFiles, ...parsed.deletedFiles]) {
      if (classifyProductFile(file)) committedProductFiles.add(file);
    }
  }

  return {
    error: null,
    gitDir,
    branch,
    headSha,
    mergeInProgress,
    baseRef,
    mergeBase,
    getHistory,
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
  precomputedRepoRev = null,
}) {
  const normTargets = [...new Set(targetFiles.filter(Boolean).map(normalizePath))];
  const deletedSet = new Set(stagedDeleted.filter(Boolean).map(normalizePath));
  const activeTargets = normTargets.filter((f) => !deletedSet.has(f));
  const deletedTargets = normTargets.filter((f) => deletedSet.has(f));
  const governedTargets = governedProductTargets(activeTargets, deletedTargets);
  if (governedTargets.length === 0) {
    return { allowed: true, reason: 'No governed apps/ product files targeted.', triggeredRules: [] };
  }

  const triggered = triggeredRulesForFiles(governedTargets);
  const triggeredIds = triggered.map((r) => r.id);
  const unregistered = unregisteredProductTargets(governedTargets);
  if (unregistered.length > 0) {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: formatUnregisteredAppReason(unregistered),
    };
  }
  const state = branchState || collectBranchState(repoRoot, baseRef, head, {
    skipWorktreeStatus: mode === 'ci-range',
    precomputedRepoRev,
  });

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

  if (mode === 'pre-commit' && state.unstagedResourceFiles.length > 0) {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Unstaged Resource edits detected (${state.unstagedResourceFiles.slice(0, 3).join(', ')}). Validate and commit Resource changes BEFORE committing apps/.`,
    };
  }
  if (mode === 'pre-write' && state.dirtyResourceFiles.length > 0) {
    return {
      allowed: false,
      triggeredRules: triggeredIds,
      reason: `Uncommitted Resource edits detected (${state.dirtyResourceFiles.slice(0, 3).join(', ')}). Validate (node process/scripts/validate-openspec.mjs) and commit Resource changes BEFORE editing apps/.`,
    };
  }

  let history;
  try {
    history = typeof state.getHistory === 'function'
      ? state.getHistory()
      : (state.order && Array.isArray(state.committedResourceFiles)
        ? { order: state.order, committedResourceFiles: state.committedResourceFiles }
        : null);
  } catch (error) {
    return { allowed: false, triggeredRules: triggeredIds, reason: `gate failed closed: could not inspect branch commits: ${error.message}` };
  }

  if (!history || !history.order || typeof history.order.ok !== 'boolean') {
    return { allowed: false, triggeredRules: triggeredIds, reason: 'gate failed closed: missing branch commit ordering state.' };
  }

  const declaredCtx = { declaredSurfaces: history.committedDeclaredSurfaces || new Set() };

  if (mode === 'pre-commit') {
    const stagedResource = stagedNorm.filter(isModeAResourceFile);
    const unsatisfiedByPrior = triggered.filter((rule) => !ruleSatisfiedBy(rule, history.committedResourceFiles, declaredCtx));
    if (unsatisfiedByPrior.length > 0 && stagedResource.length > 0) {
      return {
        allowed: false,
        triggeredRules: triggeredIds,
        reason: `Mode A violation: staged commit mixes initial Resource updates for ${unsatisfiedByPrior[0].id} with apps/ product code. Unstage apps/ and commit Resource files FIRST.`,
      };
    }
  }

  if (!history.order.ok) {
    return { allowed: false, triggeredRules: triggeredIds, reason: history.order.violations[0] };
  }

  const missing = triggered.filter((rule) => !ruleSatisfiedBy(rule, history.committedResourceFiles, declaredCtx));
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

function resolveRepoRevInfo(launchCwd, head = 'HEAD') {
  const res = tryGit(launchCwd, ['rev-parse', '--show-toplevel', '--git-dir', head, '--abbrev-ref', 'HEAD']);
  if (!res.ok || !res.out.trim()) {
    throw new Error(`could not resolve git repository root from '${launchCwd}': ${res.err || 'not inside a git repository'}`);
  }
  const lines = res.out.trim().split(/\r?\n/);
  const repoRoot = path.resolve((lines[0] || '').trim());
  const gitDir = path.resolve(launchCwd, (lines[1] || '').trim());
  const headSha = (lines[2] || '').trim();
  const branch = (lines[3] || '').trim();
  return { repoRoot, gitDir, headSha, branch };
}

async function main(args) {
  const launchCwd = process.cwd();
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
      console.log(JSON.stringify({ decision: 'deny', reason: 'Spec gate failed closed: empty hook payload on stdin.' }));
      return 0;
    }
    let payload;
    try {
      payload = JSON.parse(raw);
    } catch {
      console.log(JSON.stringify({ decision: 'deny', reason: 'Spec gate failed closed: malformed hook JSON payload.' }));
      return 0;
    }
    if (isReadOnlyToolPayload(payload)) {
      console.log(JSON.stringify({ decision: 'allow' }));
      return 0;
    }
    const repoRev = resolveRepoRevInfo(launchCwd, head);
    const { targets, unverifiableReason } = extractHookTargetInfo(payload, repoRev.repoRoot, { launchCwd });
    if (unverifiableReason) {
      console.log(JSON.stringify({ decision: 'deny', reason: unverifiableReason }));
      return 0;
    }
    const verdict = evaluateSpecGate({
      repoRoot: repoRev.repoRoot, targetFiles: targets, mode: 'pre-write', baseRef, head, precomputedRepoRev: repoRev,
    });
    console.log(JSON.stringify(verdict.allowed ? { decision: 'allow' } : { decision: 'deny', reason: verdict.reason }));
    return 0;
  }

  const repoRev = resolveRepoRevInfo(launchCwd, head);
  const { repoRoot } = repoRev;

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
      precomputedRepoRev: repoRev,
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
    const governedChanged = governedProductTargets(changedFiles, deletedFiles);
    if (governedChanged.length === 0) {
      console.log('Spec gate (ci-range) passed: No governed apps/ product files targeted.');
      return 0;
    }

    const prBody = prBodyFile ? readFileSync(prBodyFile, 'utf8') : '';
    const history = inspectBranchHistory(repoRoot, mergeBase, head);
    const { checkSyncAlignment } = await import('./check-sync-alignment.mjs');
    const syncCheck = checkSyncAlignment({
      changedFiles,
      addedFiles,
      deletedFiles,
      prBody,
      repoRoot,
      baseRef: mergeBase,
      headRef: head,
      declaredSurfaces: history.committedDeclaredSurfaces,
      branchOrder: history.order,
    });
    if (!syncCheck.ok) {
      for (const v of syncCheck.violations) console.error(`Spec gate (ci-range): ${v}`);
      return 1;
    }
    if (syncCheck.waived) {
      console.log(`Spec gate (ci-range) passed via bounded internal-bugfix waiver (${syncCheck.triggeredRules.join(', ')}).`);
      return 0;
    }
    const branchState = collectBranchState(repoRoot, mergeBase, head, {
      skipWorktreeStatus: true, precomputedHistory: history, knownMergeBase: mergeBase,
    });
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: governedChanged, stagedDeleted: deletedFiles, mode: 'ci-range', baseRef: mergeBase, head, branchState });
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
    const verdict = evaluateSpecGate({ repoRoot, targetFiles: files, mode: 'pre-write', baseRef, head, precomputedRepoRev: repoRev });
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
  main(cliArgs).then((code) => {
    process.exitCode = code;
  }).catch((error) => {
    if (cliArgs.includes('--hook-stdin')) {
      console.log(JSON.stringify({ decision: 'deny', reason: `Spec gate failed closed: ${error.message}` }));
      process.exitCode = 0;
    } else {
      console.error(`Spec gate error: ${error.message}`);
      process.exitCode = 1;
    }
  });
}
