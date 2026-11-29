import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { extractVisibleWaiverLines, extractWaiverReason } from './sync-alignment-markdown.mjs';

const rustTest = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?)\.rs$/;
const catalogTest = /(?:(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$)/;
const frontendTest = /\.test\.(?:m?js|cjs|ts)$/;
const regressionTest = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;
const waiverDeclaration = /^ {0,3}(?:[-*] {1,4})?No-Drift:[ \t]*internal-bugfix\b([\s\S]*)$/i;
const placeholderReason = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;
const graphemeSegmenter = new Intl.Segmenter('en', { granularity: 'grapheme' });
const nonVisibleChar = /[\s\p{Cf}\p{Cc}\p{Mn}\p{Me}\p{Mc}\p{Cn}\u115F\u1160\u2800\u3164\uFFA0]/gu;
const invisibleChar = /[\p{Cf}\p{Mn}\p{Me}\p{Mc}\p{Cn}\x00-\x08\x0E-\x1F\x7F-\x9F\u115F\u1160\u2800\u3164\uFFA0]/gu;
const hasExcludedSegment = (file) => /(?:^|\/)(?:\.|archive(?:\/|$))/i.test(file);
const isArtifact = (prefix, ext) => (file) => file.startsWith(prefix) && !hasExcludedSegment(file) && ext.test(file);
const fixtureExt = /\.(?:json|ya?ml)$/i;
const mockApiExt = /\.(?:m?js|cjs|ts|json|ya?ml)$/i;
const pageExt = /\.(?:html|css|m?js|svg)$/i;
const tokenExt = /\.(?:css|json|ya?ml)$/i;
const e2eExt = /\.(?:m?js|cjs|ts|py|go|rs|json|ya?ml|sh|ps1)$/i;
const isOpenSpecArtifact = (file) => !hasExcludedSegment(file) && /^(?:openspec\/specs\/[^/]+\/spec\.md|openspec\/changes\/[^/]+\/(?:proposal\.md|design\.md|tasks\.md|specs\/[^/]+\/spec\.md))$/.test(file);
const isScenarioFile = (file) => /^test-cases\/scenarios\/[^./][^/]*\.ya?ml$/i.test(file);
const isOpenApi = (file) => file === 'contracts/runtime-api/openapi.yaml';
const isPlainDoc = (file) => /\.(?:md|markdown|txt|rst|adoc)$/i.test(file) || /(?:^|\/)(?:README|CHANGELOG|LICENSE|NOTICE)$/i.test(file);
const isCoreAbi = (file) => !hasExcludedSegment(file) && (file === 'contracts/core-abi/README.md' || (file.startsWith('contracts/core-abi/') && !isPlainDoc(file)));
const isDbFixture = (file) => !hasExcludedSegment(file) && file.startsWith('test-cases/fixtures/db/') && !isPlainDoc(file);
const supports = (...predicates) => (file) => predicates.some((predicate) => predicate(file));

const rules = [
  {
    id: 'runtime-http',
    source: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//,
    test: rustTest,
    supporting: supports(isOpenApi, isArtifact('contracts/runtime-api/fixtures/', fixtureExt), isOpenSpecArtifact, isScenarioFile),
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/scenarios/',
  },
  {
    id: 'model-catalog',
    source: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/client2\/internal\/host\/models_catalog\.go$)/,
    test: catalogTest,
    supporting: supports(isOpenApi, isArtifact('contracts/runtime-api/fixtures/', fixtureExt), isOpenSpecArtifact,
      isArtifact('prototypes/mock-api/', mockApiExt), isArtifact('prototypes/pages/', pageExt), isScenarioFile),
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, prototypes/mock-api/, prototypes/pages/, or test-cases/scenarios/',
  },
  {
    id: 'client2-ui',
    source: /^apps\/client2\/internal\/desktop\/frontend\/(?:pages|onboarding|memory|styles|ui)\//,
    test: frontendTest,
    supporting: supports(isArtifact('prototypes/pages/', pageExt), isArtifact('prototypes/tokens/', tokenExt),
      isArtifact('prototypes/mock-api/', mockApiExt), isOpenSpecArtifact, isArtifact('test-cases/client2-e2e/', e2eExt)),
    supportPaths: 'prototypes/pages/, prototypes/tokens/, prototypes/mock-api/, openspec/changes/, openspec/specs/, or test-cases/client2-e2e/',
  },
  {
    id: 'cli-surface',
    source: /^(?:apps\/cli\/cli\/src\/(?:main\.rs$|mcp\/)|apps\/cli\/crates\/commands\/src\/rpc\/)/,
    test: rustTest,
    supporting: supports(isOpenApi, isArtifact('contracts/runtime-api/fixtures/', fixtureExt), isOpenSpecArtifact,
      isArtifact('test-cases/cli-e2e/', e2eExt)),
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/cli-e2e/',
  },
  {
    id: 'core-engine',
    source: /^apps\/core\/crates\/[^/]+\/src\//,
    test: rustTest,
    supporting: supports(isCoreAbi, isOpenSpecArtifact, isScenarioFile),
    supportPaths: 'contracts/core-abi/, openspec/changes/, openspec/specs/, or test-cases/scenarios/',
  },
  {
    id: 'runtime-storage',
    source: /^apps\/runtime\/crates\/storage\/src\//,
    test: rustTest,
    supporting: supports(isDbFixture, isOpenSpecArtifact, isScenarioFile),
    supportPaths: 'test-cases/fixtures/db/, openspec/changes/, openspec/specs/, or test-cases/scenarios/',
  },
  {
    id: 'client2-host',
    source: /^apps\/client2\/internal\/host\/(?!models_catalog\.go$)/,
    test: /_test\.go$/,
    supporting: supports(isOpenApi, isOpenSpecArtifact, isArtifact('test-cases/client2-e2e/', e2eExt)),
    supportPaths: 'contracts/runtime-api/openapi.yaml, openspec/changes/, openspec/specs/, or test-cases/client2-e2e/',
  },
];

function isWaiverBlockingGovernanceFile(file) {
  if (file === 'prototypes/UI_PREVIEW_SPEC.md' || file === 'openspec/config.yaml') return true;
  if (/^(?:openspec\/(?:changes|specs)\/|contracts\/core-abi\/)/.test(file)) return true;
  if (/^contracts\/runtime-api\//.test(file)) return !isPlainDoc(file);
  if (/^prototypes\/(?:pages|tokens|mock-api)\//.test(file)) return !isPlainDoc(file);
  return false;
}

export function checkSyncAlignment({ changedFiles, deletedFiles = [], prBody = '' }) {
  const activePaths = changedFiles.filter(Boolean).map((file) => file.replaceAll('\\', '/'));
  const deletedPaths = deletedFiles.filter(Boolean).map((file) => file.replaceAll('\\', '/'));
  const allPaths = [...activePaths, ...deletedPaths];
  const triggered = rules.filter(({ source, test }) =>
    allPaths.some((file) => source.test(file) && !test.test(file))
  );
  const triggeredRules = triggered.map(({ id }) => id);
  const violations = [];
  let waived = false;

  if (triggered.length > 0) {
    const { lines, refLabels } = extractVisibleWaiverLines(prBody);
    const declarations = lines.map((line) => ({ line, maskedMatch: line.masked.match(waiverDeclaration) }))
      .filter(({ maskedMatch }) => maskedMatch);
    if (declarations.length > 0) {
      const hasReason = declarations.every(({ line, maskedMatch }) => {
        if (maskedMatch[1].includes('\x01')) return false;
        const rawMatch = line.raw.match(waiverDeclaration);
        const reasonInfo = rawMatch && extractWaiverReason(rawMatch[1], refLabels);
        return reasonInfo && !reasonInfo.hasRawHtml
          && [...graphemeSegmenter.segment(reasonInfo.visibleText)].filter(({ segment }) => segment.replace(nonVisibleChar, '')).length >= 5
          && !placeholderReason.test(reasonInfo.visibleText.replace(invisibleChar, ''));
      });
      const hasRegressionTest = activePaths.some((file) => !hasExcludedSegment(file) && regressionTest.test(file));
      const hasGovernanceChanges = allPaths.some(isWaiverBlockingGovernanceFile);
      if (!hasReason) {
        violations.push('No-Drift: internal-bugfix requires a parenthesized reason of at least five non-whitespace characters without placeholders.');
      }
      if (!hasRegressionTest) {
        violations.push('No-Drift: internal-bugfix requires a changed fail-first regression test.');
      }
      if (hasGovernanceChanges) {
        violations.push('No-Drift: internal-bugfix cannot be used with contract, spec, or prototype governance changes.');
      }
      waived = hasReason && hasRegressionTest && !hasGovernanceChanges;
    }

    if (!waived) {
      for (const { id, supporting, supportPaths } of triggered) {
        if (!activePaths.some((file) => supporting(file))) {
          violations.push(`${id} requires a change in ${supportPaths}.`);
        }
      }
    }
  }

  return { ok: violations.length === 0, triggeredRules, violations, waived };
}

function main(args) {
  const usage = 'Usage: node scripts/check-sync-alignment.mjs --base <40-hex-sha> [--head <40-hex-sha>] [--pr-body-file <path>]';
  const options = new Map();
  for (let index = 0; index < args.length; index += 2) {
    const flag = args[index];
    const value = args[index + 1];
    if (!['--base', '--head', '--pr-body-file'].includes(flag) || options.has(flag) || !value || value.startsWith('--')) {
      throw new Error(usage);
    }
    options.set(flag, value);
  }

  const base = options.get('--base');
  const head = options.get('--head') ?? 'HEAD';
  const sha = /^[a-f\d]{40}$/i;
  if (!sha.test(base) || (options.has('--head') && !sha.test(head))) {
    throw new Error(usage);
  }

  const prBodyFile = options.get('--pr-body-file');
  const prBody = prBodyFile && existsSync(prBodyFile) ? readFileSync(prBodyFile, 'utf8') : '';
  const mergeBase = execFileSync('git', ['merge-base', base, head], { encoding: 'utf8' }).trim();
  const entries = execFileSync('git', ['diff', '--name-status', '-z', '--no-renames', mergeBase, head, '--'], { encoding: 'utf8' }).split('\0');
  const changedFiles = [];
  const deletedFiles = [];
  for (let index = 0; index < entries.length; index += 2) {
    const [status, file] = [entries[index], entries[index + 1]];
    if (status && file) (status === 'D' ? deletedFiles : changedFiles).push(file);
  }
  const result = checkSyncAlignment({ changedFiles, deletedFiles, prBody });

  if (!result.ok) {
    for (const violation of result.violations) {
      console.error(`Sync alignment: ${violation}`);
    }
    return 1;
  }

  const surfaces = result.triggeredRules.join(', ') || 'no governed surfaces changed';
  console.log(`Sync alignment passed (${surfaces})${result.waived ? ' with an internal-bugfix waiver' : ''}.`);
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
