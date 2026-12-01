import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { extractVisibleWaiverLines, extractWaiverReason } from './sync-alignment-markdown.mjs';
import {
  MAX_WAIVER_PRODUCT_FILES,
  REGRESSION_TEST_RE,
  SPEC_ANCHOR_RE,
  classifyProductFile,
  collectDeclaredSurfaces,
  evaluatePerSurfaceOrder,
  formatUnregisteredAppReason,
  gitRunChecked,
  hasExcludedSegment,
  inspectBranchHistory,
  isModeAResourceFile,
  isWaiverBlockingGovernanceFile,
  loadUnlockReceipt,
  normalizePath,
  parseNameStatusZ,
  resolveGitDirFast,
  ruleSatisfiedBy,
  triggeredRulesForFiles,
  unregisteredProductTargets,
  verifyAnySpecRefExists,
} from './sync-surfaces.mjs';

const DEFAULT_REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SPEC_ANCHOR_GLOBAL_RE = new RegExp(SPEC_ANCHOR_RE.source, 'g');
const waiverDeclaration = /^ {0,3}(?:[-*] {1,4})?No-Drift:[ \t]*internal-bugfix\b([\s\S]*)$/i;
const placeholderReason = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
let graphemeSegmenter = null;
const getGraphemeSegmenter = () => (graphemeSegmenter ??= new Intl.Segmenter('en', { granularity: 'grapheme' }));
const nonVisibleChar = /[\s\p{Cf}\p{Cc}\p{Mn}\p{Me}\p{Mc}\p{Cn}\u115F\u1160\u2800\u3164\uFFA0]/gu;
const invisibleChar = /[\p{Cf}\p{Mn}\p{Me}\p{Mc}\p{Cn}\x00-\x08\x0E-\x1F\x7F-\x9F\u115F\u1160\u2800\u3164\uFFA0]/gu;

export function checkCommitOrdering(commits) {
  if (!Array.isArray(commits) || commits.length === 0) {
    return { ok: true, violations: [], firstResourceCommit: null, firstProductCommit: null };
  }
  const resourceEvents = [];
  const productEvents = [];
  for (let pos = 0; pos < commits.length; pos += 1) {
    const entry = commits[pos];
    const sha = entry.sha || `#${pos + 1}`;
    const active = (entry.changedFiles || []).filter(Boolean).map(normalizePath);
    const deleted = (entry.deletedFiles || []).filter(Boolean).map(normalizePath);
    const files = active.filter((file) => isModeAResourceFile(file));
    const productFiles = [...active, ...deleted].filter((file) => Boolean(classifyProductFile(file)));
    const declaredSurfaces = new Set((entry.declaredSurfaces || []).map((s) => String(s).trim().toLowerCase()).filter(Boolean));
    if (files.length > 0) resourceEvents.push({ pos, sha, files, declaredSurfaces });
    if (productFiles.length > 0) productEvents.push({ pos, sha, productFiles });
  }
  return evaluatePerSurfaceOrder(resourceEvents, productEvents);
}

export function checkSyncAlignment({
  changedFiles,
  addedFiles = [],
  deletedFiles = [],
  prBody = '',
  commits = null,
  branchOrder = null,
  declaredSurfaces = null,
  repoRoot = DEFAULT_REPO_ROOT,
  baseRef = null,
  headRef = null,
}) {
  const addedPaths = (addedFiles || []).filter(Boolean).map(normalizePath);
  const activePaths = [...new Set([...(changedFiles || []).filter(Boolean).map(normalizePath), ...addedPaths])];
  const deletedPaths = (deletedFiles || []).filter(Boolean).map(normalizePath);
  const allPaths = [...new Set([...activePaths, ...deletedPaths])];
  const productPaths = allPaths.filter((file) => Boolean(classifyProductFile(file)));
  const addedProductPaths = addedPaths.filter((file) => Boolean(classifyProductFile(file)));
  const deletedProductPaths = deletedPaths.filter((file) => Boolean(classifyProductFile(file)));
  const registeredDeletions = deletedProductPaths.filter((file) => !classifyProductFile(file).unregistered);
  const triggered = triggeredRulesForFiles([...activePaths, ...registeredDeletions]);
  const triggeredRules = triggered.map(({ id }) => id);
  const unregistered = unregisteredProductTargets(activePaths);
  const hasUnregistered = unregistered.length > 0;
  const violations = [];
  let waived = false;

  if (triggered.length > 0) {
    const { lines, refLabels } = extractVisibleWaiverLines(prBody);
    const declarations = lines
      .map((line) => ({ line, maskedMatch: line.masked.match(waiverDeclaration) }))
      .filter(({ maskedMatch }) => maskedMatch);

    if (declarations.length > 0) {
      let hasExistingSpecAnchor = true;
      const hasReason = declarations.every(({ line, maskedMatch }) => {
        if (maskedMatch[1].includes('\x01')) return false;
        const rawMatch = line.raw.match(waiverDeclaration);
        const reasonInfo = rawMatch && extractWaiverReason(rawMatch[1], refLabels);
        if (!reasonInfo || reasonInfo.hasRawHtml) return false;
        const cleaned = reasonInfo.visibleText.replace(invisibleChar, '');
        const visibleCount = [...getGraphemeSegmenter().segment(reasonInfo.visibleText)]
          .filter(({ segment }) => segment.replace(nonVisibleChar, '')).length;
        if (visibleCount < 5 || placeholderReason.test(cleaned)) return false;
        const anchors = [...cleaned.matchAll(SPEC_ANCHOR_GLOBAL_RE)].map((m) => m[0]);
        if (anchors.length === 0 || !verifyAnySpecRefExists(repoRoot, anchors, { gitRef: baseRef })) {
          hasExistingSpecAnchor = false;
        }
        return true;
      });
      const hasRegressionTest = activePaths.some((file) => !hasExcludedSegment(file) && REGRESSION_TEST_RE.test(file));
      const hasGovernanceChanges = allPaths.some(isWaiverBlockingGovernanceFile);
      const exceedsBlastRadius = productPaths.length > MAX_WAIVER_PRODUCT_FILES;
      const hasAddedOrDeletedProduct = addedProductPaths.length > 0 || deletedProductPaths.length > 0;

      if (!hasReason) {
        violations.push('No-Drift: internal-bugfix requires a parenthesized reason of at least five non-whitespace characters without placeholders.');
      } else if (!hasExistingSpecAnchor) {
        violations.push('No-Drift: internal-bugfix must cite an existing base spec anchor (REQ-XXX-000, L-NNN, or openspec/specs/<domain>/spec.md).');
      }
      if (!hasRegressionTest) {
        violations.push('No-Drift: internal-bugfix requires a changed fail-first regression test.');
      }
      if (hasGovernanceChanges) {
        violations.push('No-Drift: internal-bugfix cannot be used with contract, spec, or prototype governance changes.');
      }
      if (exceedsBlastRadius) {
        violations.push(`No-Drift: internal-bugfix is limited to at most ${MAX_WAIVER_PRODUCT_FILES} modified product files (found ${productPaths.length}); update Resource specs first.`);
      }
      if (hasAddedOrDeletedProduct) {
        violations.push('No-Drift: internal-bugfix cannot add or delete governed product source files; update Resource specs first.');
      }
      waived = !hasUnregistered && hasReason && hasExistingSpecAnchor && hasRegressionTest && !hasGovernanceChanges && !exceedsBlastRadius && !hasAddedOrDeletedProduct;
    }

    if (!waived && !hasUnregistered) {
      const resolvedOrder = typeof branchOrder === 'function' ? branchOrder() : branchOrder;
      if (resolvedOrder && typeof resolvedOrder.ok === 'boolean') {
        if (!resolvedOrder.ok) violations.push(...resolvedOrder.violations);
      } else {
        const resolvedCommits = typeof commits === 'function' ? commits() : commits;
        if (Array.isArray(resolvedCommits) && resolvedCommits.length > 0) {
          const order = checkCommitOrdering(resolvedCommits);
          if (!order.ok) violations.push(...order.violations);
        }
      }
    }
    if (!waived) {
      if (hasUnregistered) violations.push(`unregistered-app-surface: ${formatUnregisteredAppReason(unregistered)}`);
      const resolvedDeclared = declaredSurfaces instanceof Set
        ? declaredSurfaces
        : (Array.isArray(declaredSurfaces)
          ? new Set(declaredSurfaces.map((s) => String(s).trim().toLowerCase()).filter(Boolean))
          : collectDeclaredSurfaces(repoRoot, activePaths, { gitRef: headRef }));
      for (const rule of triggered) {
        if (rule.unregistered) continue;
        if (!ruleSatisfiedBy(rule, activePaths, { declaredSurfaces: resolvedDeclared })) {
          violations.push(`${rule.id} requires a change in ${rule.supportPaths}.`);
        }
      }
    }
  }

  waived = waived && violations.length === 0;
  return { ok: violations.length === 0, triggeredRules, violations, waived };
}

function loadLocalUnlockWaiver(cwd, mergeBase) {
  const fastGitDir = resolveGitDirFast(cwd);
  if (fastGitDir && !existsSync(path.join(fastGitDir, 'respire-spec-gate.json'))) {
    return '';
  }
  try {
    const revOut = gitRunChecked(cwd, ['rev-parse', '--git-dir', '--abbrev-ref', 'HEAD']).trim().split(/\r?\n/);
    const gitDir = path.resolve(cwd, revOut[0]);
    const branch = (revOut[1] || '').trim();
    const receipt = loadUnlockReceipt(cwd, branch, mergeBase, gitDir);
    if (receipt) {
      return `No-Drift: internal-bugfix (${receipt.ref}: ${receipt.reason})`;
    }
  } catch {
    return '';
  }
  return '';
}

function main(args) {
  const usage = 'Usage: node scripts/check-sync-alignment.mjs --base <40-hex-sha> [--base-is-merge-base] [--head <40-hex-sha>] [--pr-body-file <path>] [--allow-local-unlock]';
  const options = new Map();
  let allowLocalUnlock = false;
  let baseIsMergeBase = false;
  for (let index = 0; index < args.length; index += 1) {
    const flag = args[index];
    if (flag === '--allow-local-unlock') {
      allowLocalUnlock = true;
      continue;
    }
    if (flag === '--base-is-merge-base') {
      baseIsMergeBase = true;
      continue;
    }
    const value = args[index + 1];
    if (!['--base', '--head', '--pr-body-file'].includes(flag) || options.has(flag) || !value || value.startsWith('--')) {
      throw new Error(usage);
    }
    options.set(flag, value);
    index += 1;
  }

  const base = options.get('--base');
  const head = options.get('--head') ?? 'HEAD';
  const sha = /^[a-f\d]{40}$/i;
  if (!base || !sha.test(base) || (options.has('--head') && !sha.test(head))) {
    throw new Error(usage);
  }

  const cwd = process.cwd();
  const mergeBase = baseIsMergeBase
    ? base
    : gitRunChecked(cwd, ['merge-base', base, head]).trim();
  const prBodyFile = options.get('--pr-body-file');
  let prBody = prBodyFile ? readFileSync(prBodyFile, 'utf8') : '';
  if (!prBody && allowLocalUnlock) {
    prBody = loadLocalUnlockWaiver(cwd, mergeBase);
  }
  const diffRaw = gitRunChecked(cwd, ['diff', '--name-status', '-z', '--no-renames', mergeBase, head, '--']);
  const { changedFiles, addedFiles, deletedFiles } = parseNameStatusZ(diffRaw);
  const result = checkSyncAlignment({
    changedFiles,
    addedFiles,
    deletedFiles,
    prBody,
    repoRoot: cwd,
    baseRef: mergeBase,
    headRef: head,
    branchOrder: () => inspectBranchHistory(cwd, mergeBase, head).order,
  });

  if (!result.ok) {
    for (const violation of result.violations) {
      console.error(`Sync alignment: ${violation}`);
    }
    return 1;
  }

  const surfaces = result.triggeredRules.join(', ') || 'no governed surfaces changed';
  console.log(`Sync alignment passed (${surfaces})${result.waived ? ' with a bounded internal-bugfix waiver' : ''}.`);
  return 0;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`Sync alignment: ${error.message}`);
    process.exitCode = 1;
  }
}
