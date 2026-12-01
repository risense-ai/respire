// Shared surface classification, explicit Resource-to-surface governance rules,
// and re-exports of targeted git history helpers from scripts/spec-gate-git.mjs.

const EXCLUDED_SEGMENT = /(?:^|\/)(?:\.|archive(?:\/|$))/i;
const APP_EXCLUDED_SEGMENT = /(?:^|\/)(?:\.\.?|archive)(?:\/|$)/i;
const PRODUCT_EXT = /\.(?:rs|go|js|mjs|cjs|ts|css|html|sql|proto)$/i;
const PRODUCT_MANIFEST = /(?:^|\/)(?:Cargo\.toml|Cargo\.lock|go\.mod|go\.sum|package-lock\.json)$/i;
const NON_PRODUCT_APP_DIR = /^apps\/[^/]+\/(?:docs|scripts|vendor|third-party|examples|fixtures|build|npm|connectors|test-cases|test-support|contracts|\.cargo)(?:\/|$)/i;
const NESTED_NON_PRODUCT_DIR = /(?:^|\/)(?:i18n|locales|fonts|examples|fixtures|notices|test-cases|test-support|vendor)(?:\/|$)/i;
const UNIT_TEST_FILE = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:m?js|cjs|js)$|(?:^|\/)runtime_fetch_tests\/)/i;

const FIXTURE_EXT = /\.(?:json|ya?ml)$/i;
const MOCK_API_EXT = /\.(?:m?js|cjs|ts|json|ya?ml)$/i;
const PAGE_EXT = /\.(?:html|css|m?js|svg)$/i;
const TOKEN_EXT = /\.(?:css|json|ya?ml)$/i;
const OPENSPEC_DOMAIN_SPEC_RE = /^(?:openspec\/specs\/([^/]+)\/spec\.md|openspec\/changes\/[^/]+\/specs\/([^/]+)\/spec\.md)$/;
const CHANGE_DECLARATION_DOC_RE = /^openspec\/changes\/[^/]+\/(?:proposal|design)\.md$/;
const DECLARED_SURFACES_LINE_RE = /^[ \t]*(?:[-*][ \t]+)?(?:\*\*)?Surfaces(?:\*\*)?:[ \t]*(.+)$/gim;

const classifyCache = new Map();
const resourceTruthCache = new Map();
const modeAResourceCache = new Map();

export const MAX_WAIVER_PRODUCT_FILES = 5;
export const RESOURCE_PATHSPECS = ['openspec', 'contracts', 'prototypes', 'test-cases/fixtures/db', 'test-cases/fixtures/crypto'];
export const APP_PATHSPECS = [':(icase)apps'];
export const SPEC_ANCHOR_RE = /\b(?:REQ-[A-Z]+-\d{3}|L-\d{3}|openspec\/specs\/[a-z0-9-]+\/spec\.md)\b/;
export const REGRESSION_TEST_RE = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;

export function normalizePathForPlatform(file, isWin) {
  const text = String(file || '');
  return (isWin ? text.replaceAll('\\', '/') : text).replace(/^\.\//, '');
}

export function normalizePath(file) {
  return normalizePathForPlatform(file, process.platform === 'win32');
}

export function hasExcludedSegment(file) {
  return EXCLUDED_SEGMENT.test(normalizePath(file));
}

export function isExemptAppPath(file) {
  const rel = normalizePath(file);
  return APP_EXCLUDED_SEGMENT.test(rel) || NON_PRODUCT_APP_DIR.test(rel) || NESTED_NON_PRODUCT_DIR.test(rel);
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

export function extractOpenSpecDomain(file) {
  const rel = normalizePath(file);
  if (hasExcludedSegment(rel)) return null;
  const match = rel.match(OPENSPEC_DOMAIN_SPEC_RE);
  return match ? (match[1] || match[2] || null) : null;
}

export function isChangeDeclarationDoc(file) {
  const rel = normalizePath(file);
  return !hasExcludedSegment(rel) && CHANGE_DECLARATION_DOC_RE.test(rel);
}

export function parseDeclaredSurfaces(text) {
  const surfaces = new Set();
  const content = String(text || '');
  for (const match of content.matchAll(DECLARED_SURFACES_LINE_RE)) {
    for (const token of match[1].split(/[,;\s]+/)) {
      const cleaned = token.trim().replace(/^`|`$/g, '').toLowerCase();
      if (cleaned) surfaces.add(cleaned);
    }
  }
  return surfaces;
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
  if (!/^apps\//i.test(rel)) return false;
  if (isExemptAppPath(rel)) return false;
  if ((!PRODUCT_EXT.test(rel) && !PRODUCT_MANIFEST.test(rel)) || isUnitTestFile(rel)) return false;
  return true;
}

function hasGoverningOpenSpec(files, ruleId, governingDomains, context = null) {
  if (files.some((f) => {
    const domain = extractOpenSpecDomain(f);
    return Boolean(domain && governingDomains.includes(domain));
  })) {
    return true;
  }
  const declared = context?.declaredSurfaces;
  if (declared instanceof Set && (declared.has(ruleId) || declared.has('all') || declared.has('*'))) {
    return true;
  }
  return false;
}

const UNREGISTERED_APP_GUIDANCE = 'register the new product surface in SURFACE_RULES (scripts/sync-surfaces.mjs) and governing specs (openspec/specs/governance/spec.md) first';

export const SURFACE_RULES = [
  {
    id: 'runtime-http',
    match: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//i,
    governingDomains: ['runtime-api', 'model-lifecycle', 'architecture-guardrails'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f))
      || hasGoverningOpenSpec(files, 'runtime-http', ['runtime-api', 'model-lifecycle', 'architecture-guardrails'], ctx),
    supportPaths: 'contracts/runtime-api/{openapi.yaml,fixtures/} or governing openspec/ specs (runtime-api, model-lifecycle, architecture-guardrails)',
    recommendedSpecs: ['openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'model-catalog',
    match: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/runtime\/runtime\/src\/model_control\/|apps\/client2\/internal\/host\/models_catalog\.go$)/i,
    governingDomains: ['model-lifecycle', 'runtime-api'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f) || isPrototypeArtifact(f))
      || hasGoverningOpenSpec(files, 'model-catalog', ['model-lifecycle', 'runtime-api'], ctx),
    supportPaths: 'governing openspec/ specs (model-lifecycle, runtime-api), contracts/runtime-api/, or prototypes/{pages,mock-api}/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'runtime-storage',
    match: /^apps\/runtime\/crates\/(?:storage|crypto)\/(?:src\/|Cargo\.(?:toml|lock)$)/i,
    governingDomains: ['storage-and-vault', 'architecture-guardrails'],
    satisfiedBy: (files, ctx) => files.some((f) => isDbOrCryptoFixture(f))
      || hasGoverningOpenSpec(files, 'runtime-storage', ['storage-and-vault', 'architecture-guardrails'], ctx),
    supportPaths: 'governing openspec/ specs (storage-and-vault, architecture-guardrails) or test-cases/fixtures/{db,crypto}/',
    recommendedSpecs: ['openspec/specs/storage-and-vault/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
  {
    id: 'runtime-core',
    match: /^apps\/runtime\/(?:Cargo\.(?:toml|lock)$|(?:runtime|spawn|crates\/[^/]+)\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    governingDomains: ['model-lifecycle', 'architecture-guardrails', 'runtime-api', 'storage-and-vault'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f))
      || hasGoverningOpenSpec(files, 'runtime-core', ['model-lifecycle', 'architecture-guardrails', 'runtime-api', 'storage-and-vault'], ctx),
    supportPaths: 'governing openspec/ specs (model-lifecycle, architecture-guardrails, runtime-api, storage-and-vault) or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/runtime-api/spec.md'],
  },
  {
    id: 'client2-ui',
    match: /^apps\/client2\/internal\/desktop\/frontend\//i,
    governingDomains: ['desktop-ui', 'prototypes-and-e2e'],
    satisfiedBy: (files, ctx) => files.some((f) => isPrototypeArtifact(f))
      && (files.some((f) => isUiPreviewSpec(f)) || hasGoverningOpenSpec(files, 'client2-ui', ['desktop-ui', 'prototypes-and-e2e'], ctx)),
    supportPaths: 'both prototypes/{pages,tokens,mock-api}/ AND governing openspec/ specs (desktop-ui, prototypes-and-e2e) or prototypes/UI_PREVIEW_SPEC.md',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/prototypes-and-e2e/spec.md', 'prototypes/pages/', 'prototypes/mock-api/'],
  },
  {
    id: 'client2-host',
    match: /^apps\/client2\/(?:go\.(?:mod|sum)$|(?:internal|cmd)\/)/i,
    governingDomains: ['desktop-ui', 'runtime-api', 'model-lifecycle', 'architecture-guardrails'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f))
      || hasGoverningOpenSpec(files, 'client2-host', ['desktop-ui', 'runtime-api', 'model-lifecycle', 'architecture-guardrails'], ctx),
    supportPaths: 'governing openspec/ specs (desktop-ui, runtime-api, model-lifecycle, architecture-guardrails) or contracts/runtime-api/openapi.yaml',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'cli-surface',
    match: /^apps\/cli\/(?:Cargo\.(?:toml|lock)$|(?:cli|spawn|crates\/[^/]+)\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    governingDomains: ['cli-and-mcp', 'runtime-api', 'architecture-guardrails'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f))
      || hasGoverningOpenSpec(files, 'cli-surface', ['cli-and-mcp', 'runtime-api', 'architecture-guardrails'], ctx),
    supportPaths: 'governing openspec/ specs (cli-and-mcp, runtime-api, architecture-guardrails) or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/cli-and-mcp/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'core-engine',
    match: /^apps\/core\/(?:Cargo\.(?:toml|lock)$|crates\/[^/]+\/(?:src\/|Cargo\.(?:toml|lock)$))/i,
    governingDomains: ['architecture-guardrails', 'storage-and-vault'],
    satisfiedBy: (files, ctx) => files.some((f) => isCoreAbi(f))
      || hasGoverningOpenSpec(files, 'core-engine', ['architecture-guardrails', 'storage-and-vault'], ctx),
    supportPaths: 'contracts/core-abi/ or governing openspec/ specs (architecture-guardrails, storage-and-vault)',
    recommendedSpecs: ['contracts/core-abi/README.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/storage-and-vault/spec.md'],
  },
  {
    id: 'apps-product',
    match: /^apps\/(?:core|runtime|cli|client2)\//i,
    governingDomains: ['governance', 'architecture-guardrails'],
    satisfiedBy: (files, ctx) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f) || isCoreAbi(f) || isPrototypeArtifact(f) || isUiPreviewSpec(f))
      || hasGoverningOpenSpec(files, 'apps-product', ['governance', 'architecture-guardrails'], ctx),
    supportPaths: 'governing openspec/ specs (governance, architecture-guardrails), contracts/, or prototypes/ Resource artifacts',
    recommendedSpecs: ['openspec/specs/governance/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
  {
    id: 'unregistered-app-surface',
    match: /^apps\//i,
    unregistered: true,
    supportPaths: UNREGISTERED_APP_GUIDANCE,
    recommendedSpecs: ['openspec/specs/governance/spec.md', 'scripts/sync-surfaces.mjs'],
  },
];

export function ruleSatisfiedBy(rule, files, context = null) {
  if (rule?.unregistered) throw new Error(`Cannot evaluate satisfaction for unregistered surface rule '${rule.id}'.`);
  return rule.satisfiedBy(files, context);
}

export function classifyProductFile(file) {
  const rel = normalizePath(file);
  if (classifyCache.has(rel)) return classifyCache.get(rel);
  const result = isGovernedProductCandidate(rel)
    ? (SURFACE_RULES.find((rule) => rule.match.test(rel)) ?? null)
    : null;
  classifyCache.set(rel, result);
  return result;
}

export function governedProductTargets(activeFiles, deletedFiles = []) {
  const active = new Set(activeFiles.map(normalizePath).filter((file) => Boolean(classifyProductFile(file))));
  const registeredDeleted = [...new Set(deletedFiles.map(normalizePath))].filter((file) => {
    const rule = classifyProductFile(file);
    return !active.has(file) && rule && !rule.unregistered;
  });
  return [...active, ...registeredDeleted];
}

export function unregisteredProductTargets(files) {
  return files.filter((file) => classifyProductFile(file)?.unregistered);
}

export function formatUnregisteredAppReason(files) {
  return `Unregistered apps/ product targets: ${files.join(', ')}. Please ${UNREGISTERED_APP_GUIDANCE}.`;
}

export function triggeredRulesForFiles(files) {
  const byId = new Map();
  for (const file of files) {
    const rule = classifyProductFile(file);
    if (rule && !byId.has(rule.id)) byId.set(rule.id, rule);
  }
  return SURFACE_RULES.filter((rule) => byId.has(rule.id));
}

export function evaluatePerSurfaceOrder(resourceEvents, productEvents, { firstResourceCommit = null } = {}) {
  const firstRes = resourceEvents[0] || null;
  const resolvedFirstResource = firstResourceCommit || (firstRes ? firstRes.sha : null);
  let firstProductCommit = null;
  const checkedRules = new Set();
  const priorResources = [];
  const priorDeclared = new Set();
  let resIdx = 0;

  for (const entry of productEvents) {
    const registeredFiles = (entry.productFiles || []).filter((file) => {
      const rule = classifyProductFile(file);
      return rule && !rule.unregistered;
    });
    if (registeredFiles.length === 0) continue;
    if (!firstProductCommit) firstProductCommit = entry.sha;
    if (!firstRes) {
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies product code under apps/ with no prior Resource commit (openspec/, contracts/, prototypes/, or test-cases/fixtures/{db,crypto}/).`],
        firstResourceCommit: resolvedFirstResource,
        firstProductCommit,
      };
    }

    while (resIdx < resourceEvents.length && resourceEvents[resIdx].pos < entry.pos) {
      priorResources.push(...resourceEvents[resIdx].files);
      for (const s of resourceEvents[resIdx].declaredSurfaces || []) priorDeclared.add(s);
      resIdx += 1;
    }
    const sameCommitResources = [];
    const sameDeclared = new Set();
    let sameIdx = resIdx;
    while (sameIdx < resourceEvents.length && resourceEvents[sameIdx].pos === entry.pos) {
      sameCommitResources.push(...resourceEvents[sameIdx].files);
      for (const s of resourceEvents[sameIdx].declaredSurfaces || []) sameDeclared.add(s);
      sameIdx += 1;
    }

    for (const rule of triggeredRulesForFiles(registeredFiles)) {
      if (checkedRules.has(rule.id)) continue;
      checkedRules.add(rule.id);
      if (ruleSatisfiedBy(rule, priorResources, { declaredSurfaces: priorDeclared })) continue;
      const combinedDeclared = new Set([...priorDeclared, ...sameDeclared]);
      if (sameCommitResources.length > 0 && ruleSatisfiedBy(rule, [...priorResources, ...sameCommitResources], { declaredSurfaces: combinedDeclared })) {
        return {
          ok: false,
          violations: [`Mode A violation: commit ${entry.sha} mixes initial Resource updates for ${rule.id} with product code under apps/. Commit Resource changes BEFORE modifying apps/.`],
          firstResourceCommit: resolvedFirstResource,
          firstProductCommit,
        };
      }
      if (entry.pos < firstRes.pos) {
        return {
          ok: false,
          violations: [`Mode A violation: product commit ${entry.sha} precedes first Resource commit ${resolvedFirstResource}. Commit Resource updates BEFORE modifying apps/.`],
          firstResourceCommit: resolvedFirstResource,
          firstProductCommit,
        };
      }
      return {
        ok: false,
        violations: [`Mode A violation: commit ${entry.sha} modifies ${rule.id} product code before its required Resource update (${rule.supportPaths}) was committed in a prior commit.`],
        firstResourceCommit: resolvedFirstResource,
        firstProductCommit,
      };
    }
  }
  return { ok: true, violations: [], firstResourceCommit: resolvedFirstResource, firstProductCommit };
}

export {
  collectDeclaredSurfaces,
  gitRunChecked,
  grepReqAtGitRef,
  inspectBranchHistory,
  loadUnlockReceipt,
  parseCommitNameStatusZ,
  parseNameStatusZ,
  readFileAtGitRef,
  resolveGitDirFast,
  verifyAnySpecRefExists,
  verifySpecRefExists,
} from './spec-gate-git.mjs';
