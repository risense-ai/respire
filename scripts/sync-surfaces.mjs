// Shared surface classification and Resource Truth rules for Mode A spec-first enforcement.

const EXCLUDED_SEGMENT = /(?:^|\/)(?:\.|archive(?:\/|$))/i;
const PRODUCT_EXT = /\.(?:rs|go|js|mjs|cjs|ts|css|html)$/i;
const NON_PRODUCT_APP_DIR = /^apps\/(?:core|runtime|cli|client2)\/(?:docs|scripts|vendor|third-party|examples|fixtures|build|npm|connectors|test-cases|test-support|contracts|\.cargo)\//;
const NESTED_NON_PRODUCT_DIR = /(?:^|\/)(?:i18n|locales|fonts|examples|fixtures|notices|test-cases|test-support|vendor)\//;
const UNIT_TEST_FILE = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:m?js|cjs|js)$|(?:^|\/)runtime_fetch_tests\/)/;

const FIXTURE_EXT = /\.(?:json|ya?ml)$/i;
const MOCK_API_EXT = /\.(?:m?js|cjs|ts|json|ya?ml)$/i;
const PAGE_EXT = /\.(?:html|css|m?js|svg)$/i;
const TOKEN_EXT = /\.(?:css|json|ya?ml)$/i;

export const MAX_WAIVER_PRODUCT_FILES = 5;
export const SPEC_ANCHOR_RE = /\b(?:REQ-[A-Z]+-\d{3}|L-\d{3}|openspec\/specs\/[a-z0-9-]+\/spec\.md)\b/;
export const REGRESSION_TEST_RE = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;

export function normalizePath(file) {
  return String(file || '').replaceAll('\\', '/').replace(/^\.\//, '');
}

export function hasExcludedSegment(file) {
  return EXCLUDED_SEGMENT.test(normalizePath(file));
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
  return isOpenSpecArtifact(file)
    || isOpenApi(file)
    || isOpenApiFixture(file)
    || isCoreAbi(file)
    || isPrototypeArtifact(file)
    || isUiPreviewSpec(file);
}

export function isWaiverBlockingGovernanceFile(file) {
  const rel = normalizePath(file);
  if (rel === 'prototypes/UI_PREVIEW_SPEC.md' || rel === 'openspec/config.yaml' || rel === 'openspec/feature-inventory.json') {
    return true;
  }
  if (/^(?:openspec\/(?:changes|specs)\/|contracts\/core-abi\/)/.test(rel)) return true;
  if (/^contracts\/runtime-api\//.test(rel)) return !isPlainDoc(rel);
  if (/^prototypes\/(?:pages|tokens|mock-api)\//.test(rel)) return !isPlainDoc(rel);
  return false;
}

export function isUnitTestFile(file) {
  return UNIT_TEST_FILE.test(normalizePath(file));
}

export function isGovernedProductCandidate(file) {
  const rel = normalizePath(file);
  if (!/^apps\/(?:core|runtime|cli|client2)\//.test(rel)) return false;
  if (hasExcludedSegment(rel) || NON_PRODUCT_APP_DIR.test(rel) || NESTED_NON_PRODUCT_DIR.test(rel)) return false;
  if (!PRODUCT_EXT.test(rel) || isUnitTestFile(rel)) return false;
  return true;
}

export const SURFACE_RULES = [
  {
    id: 'runtime-http',
    match: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//,
    satisfiedBy: (files) => files.some((f) => isOpenApi(f) || isOpenApiFixture(f) || isOpenSpecArtifact(f)),
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, or openspec/ specs/changes',
    recommendedSpecs: ['openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'model-catalog',
    match: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/runtime\/runtime\/src\/model_control\/|apps\/client2\/internal\/host\/models_catalog\.go$)/,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f) || isPrototypeArtifact(f)),
    supportPaths: 'openspec/ specs/changes, contracts/runtime-api/, or prototypes/{pages,mock-api}/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'runtime-storage',
    match: /^apps\/runtime\/crates\/(?:storage|crypto)\/src\//,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isDbOrCryptoFixture(f)),
    supportPaths: 'openspec/ specs/changes or test-cases/fixtures/{db,crypto}/',
    recommendedSpecs: ['openspec/specs/storage-and-vault/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
  {
    id: 'runtime-core',
    match: /^apps\/runtime\/(?:runtime|spawn|crates\/[^/]+)\/src\//,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/model-lifecycle/spec.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/runtime-api/spec.md'],
  },
  {
    id: 'client2-ui',
    match: /^apps\/client2\/internal\/desktop\/frontend\//,
    satisfiedBy: (files) => files.some((f) => isPrototypeArtifact(f))
      && files.some((f) => isOpenSpecArtifact(f) || isUiPreviewSpec(f)),
    supportPaths: 'both prototypes/{pages,tokens,mock-api}/ AND openspec/ specs/changes (or prototypes/UI_PREVIEW_SPEC.md)',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/prototypes-and-e2e/spec.md', 'prototypes/pages/', 'prototypes/mock-api/'],
  },
  {
    id: 'client2-host',
    match: /^apps\/client2\/(?:internal|cmd)\//,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/openapi.yaml',
    recommendedSpecs: ['openspec/specs/desktop-ui/spec.md', 'openspec/specs/runtime-api/spec.md', 'contracts/runtime-api/openapi.yaml'],
  },
  {
    id: 'cli-surface',
    match: /^apps\/cli\/(?:cli|spawn|crates\/[^/]+)\/src\//,
    satisfiedBy: (files) => files.some((f) => isOpenSpecArtifact(f) || isOpenApi(f) || isOpenApiFixture(f)),
    supportPaths: 'openspec/ specs/changes or contracts/runtime-api/',
    recommendedSpecs: ['openspec/specs/cli-and-mcp/spec.md', 'openspec/specs/runtime-api/spec.md', 'test-cases/cli-e2e/legacy-help-inventory.json'],
  },
  {
    id: 'core-engine',
    match: /^apps\/core\/crates\/[^/]+\/src\//,
    satisfiedBy: (files) => files.some((f) => isCoreAbi(f) || isOpenSpecArtifact(f)),
    supportPaths: 'contracts/core-abi/ or openspec/ specs/changes',
    recommendedSpecs: ['contracts/core-abi/README.md', 'openspec/specs/architecture-guardrails/spec.md', 'openspec/specs/storage-and-vault/spec.md'],
  },
  {
    id: 'apps-product',
    match: /^apps\/(?:core|runtime|cli|client2)\//,
    satisfiedBy: (files) => files.some((f) => isResourceTruthFile(f)),
    supportPaths: 'openspec/, contracts/, or prototypes/ Resource artifacts',
    recommendedSpecs: ['openspec/specs/governance/spec.md', 'openspec/specs/architecture-guardrails/spec.md'],
  },
];

export function classifyProductFile(file) {
  const rel = normalizePath(file);
  if (!isGovernedProductCandidate(rel)) return null;
  return SURFACE_RULES.find((rule) => rule.match.test(rel)) ?? null;
}

export function triggeredRulesForFiles(files) {
  const byId = new Map();
  for (const file of files) {
    const rule = classifyProductFile(file);
    if (rule && !byId.has(rule.id)) byId.set(rule.id, rule);
  }
  return SURFACE_RULES.filter((rule) => byId.has(rule.id));
}
