import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const rustTest = /(?:(?:^|\/)tests\/.*|(?:^|\/|_)tests?)\.rs$/;
const catalogTest = /(?:(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$)/;
const frontendTest = /\.test\.(?:m?js|cjs|ts)$/;
const regressionTest = /(?:^test-cases\/(?:scenarios\/[^/]+\.ya?ml$|[^/]+-e2e\/.+\.(?:m?js|cjs|ts|rs|go|py)$)|(?:^|\/)tests\/.*\.rs$|(?:^|\/|_)tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;
const waiverDeclaration = /^ {0,3}(?:[-*] {1,4})?No-Drift:[ \t]*internal-bugfix\b(.*)$/gim;
const fencePrefix = /^ {0,3}(?:(?:[-+*]|\d{1,9}[.)]) {1,4})?/.source;
const fenceLine = /(?:~{3,}[^\n]*|`{3,}[^`\n]*)$/.source;
const blockBoundary = /^[ \t]*(?:$|<!--)/.source;
const withinParagraph = `(?!${blockBoundary}|${fencePrefix}${fenceLine})`;
const topFence = /^ {0,3}(?<fence>(?<marker>`|~)\k<marker>{2,})(?!\k<marker>)(?:(?<=~)[^\n]*|[^`\n]*)(?:\n|$)[\s\S]*?(?:^ {0,3}\k<fence>\k<marker>*[ \t]*$|(?![\s\S]))/.source;
const listFence = /^ {0,3}(?:[-+*]|\d{1,9}[.)]) {1,4}(?<lfence>(?<lmarker>`|~)\k<lmarker>{2,})(?!\k<lmarker>)(?:(?<=~)[^\n]*|[^`\n]*)(?:\n|$)[\s\S]*?(?:^ {0,5}\k<lfence>\k<lmarker>*[ \t]*$|(?![\s\S]))/.source;
const indentedLine = /(?: {4,}| {0,3}\t)[^\n]*/.source;
const indentedTail = String.raw`(?:\n(?:[ \t]*\n)*${indentedLine})*`;
const indentedCode = `(?:(?:(?<![\\s\\S])|(?<=(?:(?<![\\s\\S])|\\n)[ \\t]*\\n))${indentedLine}|^ {0,3}(?:[-+*]|\\d{1,9}[.)])(?: {5,}|[ \\t]*\\t)[^\\n]*)${indentedTail}`;
const inlineCode = /(?<!`)(?<ticks>`+)(?!`)/.source + String.raw`(?:${withinParagraph}[\s\S])*?${withinParagraph}` + /(?<!`)\k<ticks>(?!`)/.source;
const htmlComment = /<!--[\s\S]*?(?:-->|(?![\s\S]))/.source;
const hiddenMarkdown = new RegExp(`${topFence}|${listFence}|${indentedCode}|${inlineCode}|${htmlComment}`, 'gm');
const placeholderReason = /<[^<>]*>|\b(?:todo|tbd|placeholder)\b/i;

const rules = [
  {
    id: 'runtime-http',
    source: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//,
    test: rustTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|test-cases\/scenarios\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/scenarios/',
  },
  {
    id: 'model-catalog',
    source: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/client2\/internal\/host\/models_catalog\.go$)/,
    test: catalogTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|prototypes\/(?:mock-api\/|pages\/)|test-cases\/scenarios\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, prototypes/mock-api/, prototypes/pages/, or test-cases/scenarios/',
  },
  {
    id: 'client2-ui',
    source: /^apps\/client2\/internal\/desktop\/frontend\/(?:pages|onboarding|memory|styles|ui)\//,
    test: frontendTest,
    supporting: /^(?:prototypes\/(?:pages\/|tokens\/|mock-api\/)|openspec\/(?:changes\/|specs\/)|test-cases\/client2-e2e\/)/,
    supportPaths: 'prototypes/pages/, prototypes/tokens/, prototypes/mock-api/, openspec/changes/, openspec/specs/, or test-cases/client2-e2e/',
  },
  {
    id: 'cli-surface',
    source: /^(?:apps\/cli\/cli\/src\/(?:main\.rs$|mcp\/)|apps\/cli\/crates\/commands\/src\/rpc\/)/,
    test: rustTest,
    supporting: /^(?:contracts\/runtime-api\/(?:openapi\.yaml$|fixtures\/)|openspec\/(?:changes\/|specs\/)|test-cases\/cli-e2e\/)/,
    supportPaths: 'contracts/runtime-api/openapi.yaml, contracts/runtime-api/fixtures/, openspec/changes/, openspec/specs/, or test-cases/cli-e2e/',
  },
];

function isWaiverBlockingGovernanceFile(file) {
  if (file === 'contracts/core-abi/README.md') return true;
  if (!/^(?:contracts|openspec|prototypes)\//.test(file)) return false;
  if (!/\.md$/i.test(file)) return true;
  return /^(?:openspec\/(?:changes|specs)\/|prototypes\/UI_PREVIEW_SPEC\.md$)/.test(file);
}

export function checkSyncAlignment({ changedFiles, prBody = '' }) {
  const paths = changedFiles.filter(Boolean).map((file) => file.replaceAll('\\', '/'));
  const triggered = rules.filter(({ source, test }) =>
    paths.some((file) => source.test(file) && !test.test(file))
  );
  const triggeredRules = triggered.map(({ id }) => id);
  const violations = [];
  let waived = false;

  if (triggered.length > 0) {
    const maskMarkdown = (hidden) => ` ${hidden.replace(/[^\n]/g, '')}\0`;
    const visibleBody = prBody.replace(/\r\n?/g, '\n').replace(hiddenMarkdown, maskMarkdown);
    const declarations = [...visibleBody.matchAll(waiverDeclaration)];
    if (declarations.length > 0) {
      const hasReason = declarations.every(([, declaration]) => {
        const reason = declaration.replaceAll('\0', '').trim().match(/^\(([^)]*)\)$/)?.[1].trim() ?? '';
        return [...reason.replace(/\s/g, '')].length >= 5 && !placeholderReason.test(reason);
      });
      const hasRegressionTest = paths.some((file) => regressionTest.test(file));
      const hasGovernanceChanges = paths.some(isWaiverBlockingGovernanceFile);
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
        if (!paths.some((file) => supporting.test(file))) {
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
  const changedFiles = execFileSync('git', ['diff', '--name-only', '-z', '--no-renames', mergeBase, head, '--'], { encoding: 'utf8' }).split('\0');
  const result = checkSyncAlignment({ changedFiles, prBody });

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
