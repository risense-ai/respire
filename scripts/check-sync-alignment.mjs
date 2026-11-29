import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const rustTest = /tests?\.rs$/;
const catalogTest = /(?:tests?\.rs|_test\.go)$/;
const frontendTest = /\.test\.(?:m?js|cjs|ts)$/;
const regressionTest = /(?:^test-cases\/|tests?\.rs$|_test\.go$|\.test\.(?:m?js|cjs|ts)$|(?:^|\/)test-[^/]+\.(?:cjs|mjs|js)$)/;
const waiverDeclaration = /No-Drift:\s*internal-bugfix\b/i;
const waiverWithReason = /No-Drift:\s*internal-bugfix\s*\([^\r\n)]{5,}\)/i;

const rules = [
  {
    id: 'runtime-http',
    source: /^apps\/runtime\/crates\/commands\/src\/runtime_http\/v1\//,
    test: rustTest,
    supporting: /^(?:contracts\/runtime-api|openspec|test-cases)\//,
    directories: 'contracts/runtime-api/, openspec/, or test-cases/',
  },
  {
    id: 'model-catalog',
    source: /^(?:apps\/runtime\/crates\/app\/src\/embedding\/|apps\/runtime\/crates\/core-sdk\/src\/model_probe\/|apps\/client2\/internal\/host\/models_catalog\.go$)/,
    test: catalogTest,
    supporting: /^(?:contracts\/runtime-api|openspec|prototypes|test-cases)\//,
    directories: 'contracts/runtime-api/, openspec/, prototypes/, or test-cases/',
  },
  {
    id: 'client2-ui',
    source: /^apps\/client2\/internal\/desktop\/frontend\/(?:pages|onboarding|memory|styles|ui)\//,
    test: frontendTest,
    supporting: /^(?:prototypes|openspec|test-cases)\//,
    directories: 'prototypes/, openspec/, or test-cases/',
  },
  {
    id: 'cli-surface',
    source: /^(?:apps\/cli\/cli\/src\/(?:main\.rs$|mcp\/)|apps\/cli\/crates\/commands\/src\/rpc\/)/,
    test: rustTest,
    supporting: /^(?:openspec|contracts|test-cases)\//,
    directories: 'openspec/, contracts/, or test-cases/',
  },
];

export function checkSyncAlignment({ changedFiles, prBody = '', commitMessages = '' }) {
  const paths = changedFiles.filter(Boolean).map((file) => file.replaceAll('\\', '/'));
  const triggered = rules.filter(({ source, test }) =>
    paths.some((file) => source.test(file) && !test.test(file))
  );
  const triggeredRules = triggered.map(({ id }) => id);
  const violations = [];
  let waived = false;

  if (triggered.length > 0) {
    const messages = [prBody, commitMessages];
    if (messages.some((message) => waiverDeclaration.test(message))) {
      const hasReason = messages.some((message) => waiverWithReason.test(message));
      const hasRegressionTest = paths.some((file) => regressionTest.test(file));
      if (!hasReason) {
        violations.push('No-Drift: internal-bugfix requires a parenthesized reason of at least five characters.');
      }
      if (!hasRegressionTest) {
        violations.push('No-Drift: internal-bugfix requires a changed fail-first regression test.');
      }
      waived = hasReason && hasRegressionTest;
    }

    if (!waived) {
      for (const { id, supporting, directories } of triggered) {
        if (!paths.some((file) => supporting.test(file))) {
          violations.push(`${id} requires a change under ${directories}.`);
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
  const commitMessages = execFileSync('git', ['log', '--format=%B', `${mergeBase}..${head}`, '--'], { encoding: 'utf8' });
  const result = checkSyncAlignment({ changedFiles, prBody, commitMessages });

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
