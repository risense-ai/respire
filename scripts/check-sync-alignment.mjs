import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { extractVisibleWaiverLines, extractWaiverReason } from './sync-alignment-markdown.mjs';
import {
  MAX_WAIVER_PRODUCT_FILES,
  REGRESSION_TEST_RE,
  SPEC_ANCHOR_RE,
  classifyProductFile,
  hasExcludedSegment,
  inspectBranchHistory,
  isModeAResourceFile,
  isWaiverBlockingGovernanceFile,
  loadUnlockReceipt,
  normalizePath,
  parseNameStatusZ,
  resolveGitDirFast,
  triggeredRulesForFiles,
  verifySpecRefExists,
} from './sync-surfaces.mjs';

const DEFAULT_REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SPEC_ANCHOR_GLOBAL_RE = new RegExp(SPEC_ANCHOR_RE.source, 'g');
const waiverDeclaration = /^ {0,3}(?:[-*] {1,4})?No-Drift:[ \t]*internal-bugfix\b([\s\S]*)$/i;
const placeholderReason = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
const graphemeSegmenter = new Intl.Segmenter('en', { granularity: 'grapheme' });
const nonVisibleChar = /[\s\p{Cf}\p{Cc}\p{Mn}\p{Me}\p{Mc}\p{Cn}\u115F\u1160\u2800\u3164\uFFA0]/gu;
const invisibleChar = /[\p{Cf}\p{Mn}\p{Me}\p{Mc}\p{Cn}\x00-\x08\x0E-\x1F\x7F-\x9F\u115F\u1160\u2800\u3164\uFFA0]/gu;

export function checkCommitOrdering(commits) {
  if (!Array.isArray(commits) || commits.length === 0) {
    return { ok: true, violations: [], firstResourceCommit: null, firstProductCommit: null };
  }
  let firstResourceIndex = -1;
  let firstProductIndex = -1;
  let firstResourceCommit = null;
  let firstProductCommit = null;

  for (let index = 0; index < commits.length; index += 1) {
    const entry = commits[index];
    const active = (entry.changedFiles || []).filter(Boolean).map(normalizePath);
    const deleted = (entry.deletedFiles || []).filter(Boolean).map(normalizePath);
    const all = [...active, ...deleted];
    const hasResource = active.some((file) => isModeAResourceFile(file));
    const hasProduct = all.some((file) => Boolean(classifyProductFile(file)));

    if (hasResource && firstResourceIndex === -1) {
      firstResourceIndex = index;
      firstResourceCommit = entry.sha || `#${index + 1}`;
    }
    if (hasProduct && firstProductIndex === -1) {
      firstProductIndex = index;
      firstProductCommit = entry.sha || `#${index + 1}`;
    }
  }

  if (firstProductIndex === -1) {
    return { ok: true, violations: [], firstResourceCommit, firstProductCommit };
  }
  if (firstResourceIndex === -1) {
    return {
      ok: false,
      violations: [`Mode A violation: commit ${firstProductCommit} modifies product code under apps/ with no prior Resource commit (openspec/, contracts/, prototypes/, or test-cases/fixtures/{db,crypto}/).`],
      firstResourceCommit,
      firstProductCommit,
    };
  }
  if (firstResourceIndex === firstProductIndex) {
    return {
      ok: false,
      violations: [`Mode A violation: commit ${firstProductCommit} mixes initial Resource updates with product code under apps/. Commit Resource changes BEFORE modifying apps/.`],
      firstResourceCommit,
      firstProductCommit,
    };
  }
  if (firstResourceIndex > firstProductIndex) {
    return {
      ok: false,
      violations: [`Mode A violation: product commit ${firstProductCommit} precedes first Resource commit ${firstResourceCommit}. Commit Resource updates BEFORE modifying apps/.`],
      firstResourceCommit,
      firstProductCommit,
    };
  }
  return { ok: true, violations: [], firstResourceCommit, firstProductCommit };
}

export function checkSyncAlignment({
  changedFiles,
  addedFiles = [],
  deletedFiles = [],
  prBody = '',
  commits = null,
  branchOrder = null,
  repoRoot = DEFAULT_REPO_ROOT,
  baseRef = null,
}) {
  const activePaths = (changedFiles || []).filter(Boolean).map(normalizePath);
  const addedPaths = (addedFiles || []).filter(Boolean).map(normalizePath);
  const deletedPaths = (deletedFiles || []).filter(Boolean).map(normalizePath);
  const allPaths = [...new Set([...activePaths, ...addedPaths, ...deletedPaths])];
  const productPaths = allPaths.filter((file) => Boolean(classifyProductFile(file)));
  const addedProductPaths = addedPaths.filter((file) => Boolean(classifyProductFile(file)));
  const deletedProductPaths = deletedPaths.filter((file) => Boolean(classifyProductFile(file)));
  const triggered = triggeredRulesForFiles(allPaths);
  const triggeredRules = triggered.map(({ id }) => id);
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
        const visibleCount = [...graphemeSegmenter.segment(reasonInfo.visibleText)]
          .filter(({ segment }) => segment.replace(nonVisibleChar, '')).length;
        if (visibleCount < 5 || placeholderReason.test(cleaned)) return false;
        const anchors = [...cleaned.matchAll(SPEC_ANCHOR_GLOBAL_RE)].map((m) => m[0]);
        if (anchors.length === 0 || !anchors.some((anchor) => verifySpecRefExists(repoRoot, anchor, { gitRef: baseRef }))) {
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
      waived = hasReason && hasExistingSpecAnchor && hasRegressionTest && !hasGovernanceChanges && !exceedsBlastRadius && !hasAddedOrDeletedProduct;
    }

    if (!waived) {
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
      for (const { id, satisfiedBy, supportPaths } of triggered) {
        if (!satisfiedBy(activePaths)) {
          violations.push(`${id} requires a change in ${supportPaths}.`);
        }
      }
    }
  }

  return { ok: violations.length === 0, triggeredRules, violations, waived };
}

function loadLocalUnlockWaiver(cwd, mergeBase) {
  const fastGitDir = resolveGitDirFast(cwd);
  if (fastGitDir && !existsSync(path.join(fastGitDir, 'respire-spec-gate.json'))) {
    return '';
  }
  try {
    const revOut = execFileSync('git', ['rev-parse', '--git-dir', '--abbrev-ref', 'HEAD'], {
      cwd, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'],
    }).trim().split(/\r?\n/);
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
    : execFileSync('git', ['merge-base', base, head], { cwd, encoding: 'utf8' }).trim();
  const prBodyFile = options.get('--pr-body-file');
  let prBody = prBodyFile ? readFileSync(prBodyFile, 'utf8') : '';
  if (!prBody && allowLocalUnlock) {
    prBody = loadLocalUnlockWaiver(cwd, mergeBase);
  }
  const diffRaw = execFileSync('git', ['diff', '--name-status', '-z', '--no-renames', mergeBase, head, '--'], { cwd, encoding: 'utf8' });
  const { changedFiles, addedFiles, deletedFiles } = parseNameStatusZ(diffRaw);
  const result = checkSyncAlignment({
    changedFiles,
    addedFiles,
    deletedFiles,
    prBody,
    repoRoot: cwd,
    baseRef: mergeBase,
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
