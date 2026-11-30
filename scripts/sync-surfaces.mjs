// Shared surface classification, Resource Truth rules, spec-anchor verification,
// worktree unlock receipt validation, and targeted git history helpers.

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';

const EXCLUDED_SEGMENT = /(?:^|\/)(?:\.|archive(?:\/|$))/i;
const PRODUCT_EXT = /\.(?:rs|go|js|mjs|cjs|ts|css|html|sql|proto)$/i;
const PRODUCT_MANIFEST = /(?:^|\/)(?:Cargo\.toml|Cargo\.lock|go\.mod|go\.sum|package-lock\.json)$/i;
const NON_PRODUCT_APP_DIR = /^apps\/(?:core|runtime|cli|client2)\/(?:docs|scripts|vendor|third-party|examples|fixtures|build|npm|connectors|test-cases|test-support|contracts|\.cargo)(?:\/|$)/i;
const NESTED_NON_PRODUCT_DIR = /(?:^|\/)(?:i18n|locales|fonts|examples|fixtures|notices|test-cases|test-support|vendor)(?:\/|$)/i;
const UNIT_TEST_FILE = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:m?js|cjs|js)$|(?:^|\/)runtime_fetch_tests\/)/i;

const FIXTURE_EXT = /\.(?:json|ya?ml)$/i;
const MOCK_API_EXT = /\.(?:m?js|cjs|ts|json|ya?ml)$/i;
const PAGE_EXT = /\.(?:html|css|m?js|svg)$/i;
const TOKEN_EXT = /\.(?:css|json|ya?ml)$/i;
const PLACEHOLDER_RE = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
const FULL_SHA_RE = /^[0-9a-f]{40}$/i;
const MAX_CACHE_ENTRIES = 128;

const classifyCache = new Map();
const resourceTruthCache = new Map();
const modeAResourceCache = new Map();
const inventoryReqCache = new Map();
const gitFileCache = new Map();

function boundedSet(map, key, value, limit = MAX_CACHE_ENTRIES) {
  if (map.size >= limit && !map.has(key)) map.delete(map.keys().next().value);
  map.set(key, value);
}

export const MAX_WAIVER_PRODUCT_FILES = 5;
export const RESOURCE_PATHSPECS = ['openspec', 'contracts', 'prototypes', 'test-cases/fixtures/db', 'test-cases/fixtures/crypto'];
export const APP_PATHSPECS = ['apps/core', 'apps/runtime', 'apps/cli', 'apps/client2'];
export const SPEC_ANCHOR_RE = /\b(?:REQ-[A-Z]+-\d{3}|L-\d{3}|openspec\/specs\/[a-z0-9-]+\/spec\.md)\b/;
export const REGRESSION_TEST_RE = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;

export function normalizePath(file) {
  return String(file || '').replaceAll('\\', '/').replace(/^\.\//, '');
}

export function hasExcludedSegment(file) {
  return EXCLUDED_SEGMENT.test(normalizePath(file));
}

export function isExemptAppPath(file) {
  const rel = normalizePath(file);
  return hasExcludedSegment(rel) || NON_PRODUCT_APP_DIR.test(rel) || NESTED_NON_PRODUCT_DIR.test(rel);
}

export function isPlainDoc(file) {
  const rel = normalizePath(file);
  return /\.(?:md|markdown|txt|rst|adoc)$/i.test(rel) || /(?:^|\/)(?:README|CHANGELOG|LICENSE|NOTICE)$/i.test(rel);
}

function isArtifact(prefix, ext) {
  return (file) => {
    const rel = normalizePath(file);
    return rel.startsWith(prefix) && !hasExcludedSegment(rel) && ext.test(rel);
  };
}

export function isOpenSpecArtifact(file) {
  const rel = normalizePath(file);
  if (hasExcludedSegment(rel)) return false;
  return /^(?:openspec\/specs\/[^/]+\/spec\.md|openspec\/changes\/[^/]+\/(?:proposal\.md|design\.md|tasks\.md|specs\/[^/]+\/spec\.md)|openspec\/feature-inventory\.json)$/.test(rel);
}

export function isOpenApi(file) {
  return normalizePath(file) === 'contracts/runtime-api/openapi.yaml';
}

export const isOpenApiFixture = isArtifact('contracts/runtime-api/fixtures/', FIXTURE_EXT);

export function isCoreAbi(file) {
  const rel = normalizePath(file);
  if (hasExcludedSegment(rel)) return false;
  return rel === 'contracts/core-abi/README.md' || (rel.startsWith('contracts/core-abi/') && !isPlainDoc(rel));
}

export const isPrototypePage = isArtifact('prototypes/pages/', PAGE_EXT);
export const isPrototypeToken = isArtifact('prototypes/tokens/', TOKEN_EXT);
export const isPrototypeMockApi = isArtifact('prototypes/mock-api/', MOCK_API_EXT);

export function isPrototypeArtifact(file) {
  return isPrototypePage(file) || isPrototypeToken(file) || isPrototypeMockApi(file);
}

export function isUiPreviewSpec(file) {
  return normalizePath(file) === 'prototypes/UI_PREVIEW_SPEC.md';
}

export function isDbOrCryptoFixture(file) {
  const rel = normalizePath(file);
  return !hasExcludedSegment(rel) && /^test-cases\/fixtures\/(?:db|crypto)\//.test(rel) && !isPlainDoc(rel);
}

export function isResourceTruthFile(file) {
  const rel = normalizePath(file);
  if (resourceTruthCache.has(rel)) return resourceTruthCache.get(rel);
  const result = isOpenSpecArtifact(rel) || isOpenApi(rel) || isOpenApiFixture(rel)
    || isCoreAbi(rel) || isPrototypeArtifact(rel) || isUiPreviewSpec(rel);
  resourceTruthCache.set(rel, result);
  return result;
}

export function isModeAResourceFile(file) {
  const rel = normalizePath(file);
  if (modeAResourceCache.has(rel)) return modeAResourceCache.get(rel);
  const result = isResourceTruthFile(rel) || isDbOrCryptoFixture(rel);
  modeAResourceCache.set(rel, result);
  return result;
}

export function isWaiverBlockingGovernanceFile(file) {
  const rel = normalizePath(file);
  if (rel === 'prototypes/UI_PREVIEW_SPEC.md' || rel === 'openspec/config.yaml' || rel === 'openspec/feature-inventory.json') return true;
  if (/^(?:openspec\/(?:changes|specs)\/|contracts\/core-abi\/)/.test(rel)) return true;
  if (/^contracts\/runtime-api\//.test(rel)) return !isPlainDoc(rel);
  if (/^prototypes\/(?:pages|tokens|mock-api)\//.test(rel)) return !isPlainDoc(rel);
  return isDbOrCryptoFixture(rel);
}

export function isUnitTestFile(file) {
  return UNIT_TEST_FILE.test(normalizePath(file));
}

export function isGovernedProductCandidate(file) {
  const rel = normalizePath(file);
  if (!/^apps\/(?:core|runtime|cli|client2)\//i.test(rel)) return false;
  if (isExemptAppPath(rel)) return false;
  if ((!PRODUCT_EXT.test(rel) && !PRODUCT_MANIFEST.test(rel)) || isUnitTestFile(rel)) return false;
  return true;
}

export const SURFACE_RULES = [
  {
    id: 'runtime-http',
    match: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//i,
    satisfiedBy: (files) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f) || isOpenSpecArtifact(f)),
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, or openspec/ specs/changes',
    recommendedSpecs: ['openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'model-catalog',
    match: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/runtime\/runtime\/src\/model_control\/|apps\/client2\/internal\/host\/models_catalog\.go$)/i,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f) || isPrototypeArtifact(f)),
    supportPaths: 'openspec/ specs/changes, contracts/runtime-api/, or prototypes/{pages,mock-api}/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'runtime-storage',
    match: /^apps\/runtime\/crates\/(?:storage|crypto)\/(?:src\/|Cargo\.(?:toml|lock)$)/i,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isDbOrCryptoFixture(f)),
    supportPaths: 'openspec/ specs/changes or test-cases/fixtures/{db,crypto}/',
    recommendedSpecs: ['openspec/specs/storage-and-vault/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
  {
    id: 'runtime-core',
    match: /^apps\/runtime\/(?:Cargo\.(?:toml|lock)$|(?:runtime|spawn|crates\/[^/]+)\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/runtime-api/spec.md'],
  },
  {
    id: 'client2-ui',
    match: /^apps\/client2\/internal\/desktop\/frontend\//i,
    satisfiedBy: (files) => files.some((f) => isPrototypeArtifact(f))
      && files.some((f) => isOpenSpecArtifact(f) || isUiPreviewSpec(f)),
    supportPaths: 'both prototypes/{pages,tokens,mock-api}/ AND openspec/ specs/changes (or prototypes/UI_PREVIEW_SPEC.md)',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/prototypes-and-e2e/spec.md', 'prototypes/pages/', 'prototypes/mock-api/'],
  },
  {
    id: 'client2-host',
    match: /^apps\/client2\/(?:go\.(?:mod|sum)$|(?:internal|cmd)\/)/i,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/openapi.yaml',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'cli-surface',
    match: /^apps\/cli\/(?:Cargo\.(?:toml|lock)$|(?:cli|spawn|crates\/[^/]+)\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/cli-and-mcp/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'core-engine',
    match: /^apps\/core\/(?:Cargo\.(?:toml|lock)$|crates\/[^/]+\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    satisfiedBy: (files) => files.some((f) => isCoreAbi(f) || isOpenSpecArtifact(f)),
    supportPaths: 'contracts/core-abi/ or openspec/ specs/changes',
    recommendedSpecs: ['contracts/core-abi/README.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/storage-and-vault/spec.md'],
  },
  {
    id: 'apps-product',
    match: /^apps\/(?:core|runtime|cli|client2)\//i,
    satisfiedBy: (files) => files.some((f) => isResourceTruthFile(f)),
    supportPaths: 'openspec/, contracts/, or prototypes/ Resource artifacts',
    recommendedSpecs: ['openspec/specs/governance/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
];

export function classifyProductFile(file) {
  const rel = normalizePath(file);
  if (classifyCache.has(rel)) return classifyCache.get(rel);
  const result = isGovernedProductCandidate(rel)
    ? (SURFACE_RULES.find((rule) => rule.match.test(rel)) ?? null)
    : null;
  classifyCache.set(rel, result);
  return result;
}

export function triggeredRulesForFiles(files) {
  const byId = new Map();
  for (const file of files) {
    const rule = classifyProductFile(file);
    if (rule && !byId.has(rule.id)) byId.set(rule.id, rule);
  }
  return SURFACE_RULES.filter((rule) => byId.has(rule.id));
}

export function resolveGitDirFast(cwd) {
  const dotGit = path.join(cwd, '.git');
  try {
    const st = statSync(dotGit);
    if (st.isDirectory()) return dotGit;
    if (st.isFile()) {
      const m = readFileSync(dotGit, 'utf8').trim().match(/^gitdir:\s*(.+)$/i);
      if (m) return path.resolve(cwd, m[1].trim());
    }
  } catch {
    return null;
  }
  return null;
}

export function gitRunChecked(cwd, args, opts = {}) {
  try {
    return execFileSync('git', args, {
      cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['pipe', 'pipe', 'pipe'], ...opts,
    });
  } catch (error) {
    if (error?.code === 'ENOBUFS') {
      throw new Error('branch history too large to inspect in memory (git output exceeded buffer limit); rebase onto latest main or split the branch');
    }
    throw error;
  }
}

export function readFileAtGitRef(repoRoot, gitRef, relPath) {
  const cacheable = FULL_SHA_RE.test(String(gitRef || ''));
  const key = cacheable ? `${path.resolve(repoRoot)}\0${gitRef}\0${relPath}` : null;
  if (cacheable && gitFileCache.has(key)) return gitFileCache.get(key);
  try {
    const content = gitRunChecked(repoRoot, ['show', `${gitRef}:${relPath}`]);
    if (cacheable) boundedSet(gitFileCache, key, content);
    return content;
  } catch (error) {
    const errText = String(error.stderr || error.message || '').trim();
    if (/(?:exists on disk, but not in|does not exist in)\b/.test(errText)) {
      try {
        gitRunChecked(repoRoot, ['cat-file', '-e', `${gitRef}^{commit}`]);
        if (cacheable) boundedSet(gitFileCache, key, null);
        return null;
      } catch {
        throw new Error(`git show ${gitRef}:${relPath} failed: invalid or unfetched git ref '${gitRef}'`);
      }
    }
    throw new Error(`git show ${gitRef}:${relPath} failed: ${errText}`);
  }
}

export function grepReqAtGitRef(repoRoot, gitRef, ref) {
  const pattern = `^#{2,4}[[:space:]]+Requirement:[[:space:]]+\\[${ref}\\]`;
  try {
    gitRunChecked(repoRoot, ['grep', '-q', '-E', pattern, gitRef, '--', 'openspec/specs']);
    return true;
  } catch (error) {
    if (error.status === 1) return false;
    const errText = String(error.stderr || error.message || '').trim();
    throw new Error(`git grep ${ref} at ${gitRef} failed: ${errText}`);
  }
}

function getInventoryReqSet(repoRoot, gitRef = null) {
  const rootKey = path.resolve(repoRoot);
  if (gitRef) {
    const cacheable = FULL_SHA_RE.test(String(gitRef));
    const cacheKey = cacheable ? `${rootKey}\0ref:${gitRef}` : null;
    if (cacheable && inventoryReqCache.has(cacheKey)) return inventoryReqCache.get(cacheKey);
    const invText = readFileAtGitRef(repoRoot, gitRef, 'openspec/feature-inventory.json');
    let result = null;
    if (invText !== null) {
      try {
        const inv = JSON.parse(invText);
        result = inv?.requirements && typeof inv.requirements === 'object'
          ? new Set(Object.keys(inv.requirements))
          : 'invalid';
      } catch {
        result = 'invalid';
      }
    }
    if (cacheable) boundedSet(inventoryReqCache, cacheKey, result, 64);
    return result;
  }

  const invPath = path.join(repoRoot, 'openspec', 'feature-inventory.json');
  if (!existsSync(invPath)) return null;
  const st = statSync(invPath);
  const cacheKey = `${rootKey}\0wt`;
  const cached = inventoryReqCache.get(cacheKey);
  if (cached && cached.mtimeMs === st.mtimeMs && cached.size === st.size) {
    return cached.value;
  }
  let value = 'invalid';
  try {
    const inv = JSON.parse(readFileSync(invPath, 'utf8'));
    value = inv?.requirements && typeof inv.requirements === 'object'
      ? new Set(Object.keys(inv.requirements))
      : 'invalid';
  } catch {
    value = 'invalid';
  }
  boundedSet(inventoryReqCache, cacheKey, { mtimeMs: st.mtimeMs, size: st.size, value }, 64);
  return value;
}

export function verifyAnySpecRefExists(repoRoot, refs, { gitRef = null } = {}) {
  if (!repoRoot || !Array.isArray(refs) || refs.length === 0) return false;
  const valid = [...new Set(refs.filter((r) => r && SPEC_ANCHOR_RE.test(r)))];
  if (valid.length === 0) return false;
  if (!gitRef) return valid.some((r) => verifySpecRefExists(repoRoot, r));

  const specPaths = valid.filter((r) => r.startsWith('openspec/specs/'));
  const lessons = valid.filter((r) => /^L-\d{3}$/.test(r));
  const reqIds = valid.filter((r) => /^REQ-[A-Z]+-\d{3}$/.test(r));

  if (reqIds.length > 0) {
    const reqSet = getInventoryReqSet(repoRoot, gitRef);
    if (reqSet && reqSet !== 'invalid' && reqIds.some((r) => reqSet.has(r))) return true;
  }
  if (specPaths.length > 0) {
    const lines = gitRunChecked(repoRoot, ['cat-file', '--batch-check=%(objecttype)'], {
      input: `${gitRef}^{commit}\n${specPaths.map((p) => `${gitRef}:${p}`).join('\n')}\n`,
    }).trim().split(/\r?\n/);
    if (lines[0] !== 'commit') throw new Error(`git cat-file ${gitRef} failed: invalid or unfetched git ref '${gitRef}'`);
    if (lines.slice(1).some((type) => type === 'blob')) return true;
  }
  if (lessons.length > 0) {
    const lessonsText = readFileAtGitRef(repoRoot, gitRef, 'LESSONS.md');
    if (lessonsText !== null && lessons.some((ref) => new RegExp(`^###\\s+${ref}\\b`, 'm').test(lessonsText))) return true;
  }
  if (reqIds.length > 0) {
    const pattern = `^#{2,4}[[:space:]]+Requirement:[[:space:]]+\\[(${reqIds.join('|')})\\]`;
    try {
      gitRunChecked(repoRoot, ['grep', '-q', '-E', pattern, gitRef, '--', 'openspec/specs']);
      return true;
    } catch (error) {
      if (error.status !== 1) throw new Error(`git grep at ${gitRef} failed: ${String(error.stderr || error.message || '').trim()}`);
    }
  }
  return false;
}

export function verifySpecRefExists(repoRoot, ref, { gitRef = null } = {}) {
  if (!repoRoot || !ref || !SPEC_ANCHOR_RE.test(ref)) return false;
  if (gitRef) {
    if (ref.startsWith('openspec/specs/')) return readFileAtGitRef(repoRoot, gitRef, ref) !== null;
    if (/^L-\d{3}$/.test(ref)) {
      const lessonsText = readFileAtGitRef(repoRoot, gitRef, 'LESSONS.md');
      return lessonsText !== null && new RegExp(`^###\\s+${ref}\\b`, 'm').test(lessonsText);
    }
    if (/^REQ-[A-Z]+-\d{3}$/.test(ref)) {
      const reqSet = getInventoryReqSet(repoRoot, gitRef);
      if (reqSet === 'invalid') return false;
      if (reqSet && reqSet.has(ref)) return true;
      return grepReqAtGitRef(repoRoot, gitRef, ref);
    }
    return false;
  }
  if (ref.startsWith('openspec/specs/')) return existsSync(path.join(repoRoot, ref));
  if (/^L-\d{3}$/.test(ref)) {
    const lessonsPath = path.join(repoRoot, 'LESSONS.md');
    return existsSync(lessonsPath) && new RegExp(`^###\\s+${ref}\\b`, 'm').test(readFileSync(lessonsPath, 'utf8'));
  }
  if (/^REQ-[A-Z]+-\d{3}$/.test(ref)) {
    const reqSet = getInventoryReqSet(repoRoot, null);
    if (reqSet === 'invalid') return false;
    if (reqSet && reqSet.has(ref)) return true;
    const specsDir = path.join(repoRoot, 'openspec', 'specs');
    if (existsSync(specsDir)) {
      const reqRe = new RegExp(`^#{2,4}\\s+Requirement:\\s+\\[${ref}\\]`, 'm');
      for (const entry of readdirSync(specsDir, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue;
        const specFile = path.join(specsDir, entry.name, 'spec.md');
        if (existsSync(specFile) && reqRe.test(readFileSync(specFile, 'utf8'))) return true;
      }
    }
  }
  return false;
}

export function loadUnlockReceipt(repoRoot, branch, mergeBase, resolvedGitDir = null) {
  let gitDir = resolvedGitDir || resolveGitDirFast(repoRoot);
  if (!gitDir) {
    try {
      gitDir = path.resolve(repoRoot, gitRunChecked(repoRoot, ['rev-parse', '--git-dir']).trim());
    } catch {
      return null;
    }
  }
  const receiptPath = path.join(gitDir, 'respire-spec-gate.json');
  if (!existsSync(receiptPath)) return null;
  try {
    const receipt = JSON.parse(readFileSync(receiptPath, 'utf8'));
    if (receipt?.schema !== 1 || receipt?.mode !== 'bugfix') return null;
    if (receipt.branch !== branch || receipt.merge_base !== mergeBase) return null;
    const reason = String(receipt.reason || '').trim();
    if (reason.replace(/\s+/g, '').length < 5 || PLACEHOLDER_RE.test(reason)) return null;
    if (!verifySpecRefExists(repoRoot, String(receipt.ref || ''), { gitRef: mergeBase })) return null;
    return receipt;
  } catch {
    return null;
  }
}

export function parseNameStatusZ(raw) {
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

function parseCommitNameStatusZ(raw) {
  if (!raw) return [];
  const tokens = raw.split('\0');
  const commits = [];
  let current = null;
  const headerRe = /^(?:\r?\n)?\x1e([0-9a-f]{40})$/;

  for (let i = 0; i < tokens.length; ) {
    const token = tokens[i];
    const headerMatch = token.match(headerRe);
    if (headerMatch) {
      current = {
        fullSha: headerMatch[1],
        sha: headerMatch[1].slice(0, 12),
        changedFiles: [],
        addedFiles: [],
        deletedFiles: [],
      };
      commits.push(current);
      i += 1;
      continue;
    }
    const status = token.replace(/^\r?\n/, '');
    if (!current || !status) {
      i += 1;
      continue;
    }
    const file = tokens[i + 1];
    i += 2;
    if (!file) continue;
    const norm = normalizePath(file);
    if (status === 'D') current.deletedFiles.push(norm);
    else if (status === 'A') {
      current.changedFiles.push(norm);
      current.addedFiles.push(norm);
    } else {
      current.changedFiles.push(norm);
    }
  }
  return commits;
}

function inspectProductEntries(cwd, shas, onProductCommit) {
  let chunkSize = 32;
  for (let offset = 0; offset < shas.length; ) {
    const chunk = shas.slice(offset, offset + chunkSize);
    offset += chunk.length;
    const diffRaw = gitRunChecked(
      cwd,
      ['diff-tree', '--stdin', '--name-status', '-z', '--no-renames', '-r', '--root', '--format=%x1e%H', '--', ...APP_PATHSPECS],
      { input: `${chunk.join('\n')}\n` },
    );
    for (const entry of parseCommitNameStatusZ(diffRaw)) {
      const productFiles = [...entry.changedFiles, ...entry.deletedFiles].filter((f) => Boolean(classifyProductFile(f)));
      if (productFiles.length === 0) continue;
      const stop = onProductCommit(entry, productFiles);
      if (stop) return stop;
    }
    chunkSize = Math.min(256, chunkSize * 2);
  }
  return null;
}

export function inspectBranchHistory(cwd, mergeBase, head = 'HEAD') {
  const emptyOrder = { ok: true, violations: [], firstResourceCommit: null, firstProductCommit: null };
  if (!mergeBase) {
    return { committedResourceFiles: [], order: emptyOrder };
  }

  // 1. Targeted Resource-only log (small even on 3000+ commit branches).
  const resRaw = gitRunChecked(cwd, [
    'log', '--reverse', '--no-merges', '--name-status', '-z', '--no-renames', '--format=%x1e%H',
    `${mergeBase}..${head}`, '--', ...RESOURCE_PATHSPECS,
  ]);
  const resourceCommits = parseCommitNameStatusZ(resRaw);

  // 2. SHA-only commit ordering; avoid pathspec rev-list on the common fast path.
  const allShas = gitRunChecked(cwd, ['rev-list', '--reverse', '--no-merges', `${mergeBase}..${head}`])
    .trim().split(/\r?\n/).filter(Boolean);
  const posBySha = new Map(allShas.map((sha, idx) => [sha, idx]));

  const committedResourceFiles = [];
  const resourceEvents = [];
  for (const entry of resourceCommits) {
    const files = entry.changedFiles.filter((file) => isModeAResourceFile(file));
    if (files.length === 0) continue;
    committedResourceFiles.push(...files);
    const pos = posBySha.get(entry.fullSha);
    if (pos !== undefined) resourceEvents.push({ pos, sha: entry.sha, fullSha: entry.fullSha, files });
  }
  resourceEvents.sort((a, b) => a.pos - b.pos);
  if (allShas.length === 0) {
    return { committedResourceFiles, order: emptyOrder };
  }

  const firstRes = resourceEvents[0] || null;
  const lastRes = resourceEvents[resourceEvents.length - 1] || null;
  const firstResourceCommit = firstRes ? firstRes.sha : null;
  const windowLimit = lastRes ? (lastRes.pos + 1) : allShas.length;

  let firstProductCommit = null;
  const checkedRules = new Set();
  const checkEntry = (entry, productFiles) => {
    if (!firstProductCommit) firstProductCommit = entry.sha;
    const pos = posBySha.get(entry.fullSha) ?? -1;
    if (!firstRes) {
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies product code under apps/ with no prior Resource commit (openspec/, contracts/, prototypes/, or test-cases/fixtures/{db,crypto}/).`],
        firstResourceCommit,
        firstProductCommit,
      };
    }
    const priorResources = [];
    const sameCommitResources = [];
    for (const ev of resourceEvents) {
      if (ev.pos < pos) priorResources.push(...ev.files);
      else if (ev.pos === pos) sameCommitResources.push(...ev.files);
      else break;
    }
    for (const rule of triggeredRulesForFiles(productFiles)) {
      if (checkedRules.has(rule.id)) continue;
      checkedRules.add(rule.id);
      if (rule.satisfiedBy(priorResources)) continue;
      if (sameCommitResources.length > 0 && rule.satisfiedBy([...priorResources, ...sameCommitResources])) {
        return {
          ok: false,
          violations: [`Mode A violation: commit ${entry.sha} mixes initial Resource updates for ${rule.id} with product code under apps/. Commit Resource changes BEFORE modifying apps/.`],
          firstResourceCommit,
          firstProductCommit,
        };
      }
      if (pos < firstRes.pos) {
        return {
          ok: false,
          violations: [`Mode A violation: product commit ${entry.sha} precedes first Resource commit ${firstResourceCommit}. Commit Resource updates BEFORE modifying apps/.`],
          firstResourceCommit,
          firstProductCommit,
        };
      }
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies ${rule.id} product code before its required Resource update (${rule.supportPaths}) was committed in a prior commit.`],
        firstResourceCommit,
        firstProductCommit,
      };
    }
    return null;
  };

  // Only commits up to lastResourcePos can ever violate per-surface ordering (commits after lastRes have all resources strictly prior).
  const initialWindow = allShas.slice(0, Math.min(windowLimit, 32));
  let violationOrder = inspectProductEntries(cwd, initialWindow, checkEntry);
  if (!violationOrder && windowLimit > initialWindow.length) {
    const appShas = gitRunChecked(cwd, [
      'rev-list', '--reverse', '--no-merges', `${mergeBase}..${head}`, '--', ...APP_PATHSPECS,
    ]).trim().split(/\r?\n/).filter(Boolean);
    const remaining = appShas.filter((sha) => {
      const pos = posBySha.get(sha);
      return pos !== undefined && pos >= initialWindow.length && pos < windowLimit;
    });
    violationOrder = inspectProductEntries(cwd, remaining, checkEntry);
  }

  return {
    committedResourceFiles,
    order: violationOrder || { ok: true, violations: [], firstResourceCommit, firstProductCommit },
  };
}
