import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { buildPlan, changedPaths, needsRustPanicGuard, parseArgs, scopesForPaths } from './verify.mjs';

test('default plan matches repository checks and includes both workflow test suites', () => {
  const options = parseArgs([]);
  assert.deepEqual(options, { scope: 'check', base: null, changed: null, prePush: null, dryRun: false });
  const plan = buildPlan(options);
  assert.equal(plan.length, 3);
  assert.deepEqual(plan.slice(0, 2).map(step => step.args), [
    ['scripts/check-guardrails.mjs'], ['scripts/check-docs.mjs'],
  ]);
  assert.deepEqual(plan[2].args, ['--test', 'scripts/check-docs.test.mjs', 'scripts/check-runtime-identity-flags.test.mjs',
    'scripts/bump-version.test.mjs', 'scripts/release-notes.test.mjs', 'scripts/dev-stack.test.mjs',
    'scripts/publish-cli-npm.test.mjs', 'scripts/verify.test.mjs', 'scripts/pr-merge-ready.test.mjs']);
});

test('flags parse values and reject unknown, missing, or conflicting options', () => {
  assert.equal(parseArgs(['--changed']).changed, 'origin/main');
  assert.equal(parseArgs(['--changed', 'HEAD~1', '--dry-run']).changed, 'HEAD~1');
  assert.equal(parseArgs(['--base', 'abc', '--scope', 'cli']).base, 'abc');
  for (const args of [['--base'], ['--scope'], ['--scope', 'bad'], ['--bad'],
    ['--scope', '--dry-run'], ['--changed', '--scope', 'check'], ['--base', '-bad']]) {
    assert.throws(() => parseArgs(args));
  }
});

test('changed paths select components once, with shared check scripts and docs', () => {
  assert.deepEqual(scopesForPaths([]), ['check']);
  assert.deepEqual(scopesForPaths(['scripts/verify.mjs', 'docs/code-standards.md']), ['check']);
  assert.deepEqual(scopesForPaths(['apps/core/src/lib.rs', 'apps/runtime/Cargo.toml',
    'apps/cli/README.md', 'apps/client2/frontend/a.js', 'apps/core/README.md']),
  ['check', 'core', 'runtime', 'cli', 'client2', 'ui']);
  assert.deepEqual(scopesForPaths(['apps\\cli\\cli\\build.rs', 'apps/core-other/a.rs']), ['check', 'cli']);
  const plan = buildPlan(parseArgs(['--changed']), ['apps/cli/Cargo.toml']);
  assert.equal(plan.length, 5);
  assert.deepEqual(plan[3], { command: 'cargo', args: ['test', '--locked', '--manifest-path', 'packages/runtime-sdk-rs/Cargo.toml'] });
  assert.deepEqual(plan[4], { command: 'cargo', args: ['test', '--locked', '--workspace'], cwd: 'apps/cli' });
});

test('shared SDK and contract paths select their consuming components', () => {
  assert.deepEqual(scopesForPaths(['packages/runtime-sdk-go/client.go']), ['check', 'client2']);
  assert.deepEqual(scopesForPaths(['packages/runtime-sdk-rs/src/lib.rs']), ['check', 'cli']);
  assert.deepEqual(scopesForPaths(['packages/runtime-sdk-ts/src/index.ts']), ['check', 'ui']);
  assert.deepEqual(scopesForPaths(['contracts/runtime-api/openapi.yaml']), ['check', 'runtime', 'cli', 'client2']);
  assert.deepEqual(scopesForPaths(['contracts/core-abi/README.md']), ['check', 'core', 'runtime']);
});

test('changed paths include untracked source files and exclude ignored files', () => {
  const cwd = mkdtempSync(join(tmpdir(), 'respire-verify-'));
  const git = (...args) => {
    const result = spawnSync('git', args, { cwd, encoding: 'utf8', windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
  };
  try {
    git('init');
    writeFileSync(join(cwd, '.gitignore'), 'ignored.js\n');
    git('add', '.gitignore');
    git('-c', 'user.name=Verify Test', '-c', 'user.email=verify@example.invalid',
      '-c', 'commit.gpgsign=false', 'commit', '-m', 'Initialize fixture');
    writeFileSync(join(cwd, '.gitignore'), 'ignored.js\nother.js\n');
    mkdirSync(join(cwd, 'apps/cli'), { recursive: true });
    writeFileSync(join(cwd, 'apps/cli/new.rs'), '// Untracked source\n');
    writeFileSync(join(cwd, 'ignored.js'), '// Ignored source\n');
    const paths = changedPaths('HEAD', cwd);
    assert.deepEqual(paths.sort(), ['.gitignore', 'apps/cli/new.rs']);
    assert.deepEqual(scopesForPaths(paths), ['check', 'cli']);
    assert.deepEqual(changedPaths('HEAD', cwd, 'HEAD'), []);
    assert.throws(() => changedPaths('missing-base', cwd), /./);
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
});

test('component plans preserve Makefile commands and platform tags without make', () => {
  const plan = buildPlan(parseArgs(['--scope', 'all', '--base', 'abc']), [], 'linux');
  assert.equal(plan.length, 12);
  assert.deepEqual(plan[3].args, ['scripts/check-line-ratchet.mjs', '--base', 'abc']);
  assert.deepEqual(plan[4].args, ['test', '--locked', '--manifest-path', 'apps/core/Cargo.toml']);
  assert.deepEqual(plan[5].args, ['test', '--locked', '--manifest-path', 'apps/runtime/Cargo.toml', '--workspace', '--lib', '--tests', '--bins']);
  assert.deepEqual(plan[6].args, ['test', '--locked', '--manifest-path', 'packages/runtime-sdk-rs/Cargo.toml']);
  assert.deepEqual(plan[8].args, ['-C', 'packages/runtime-sdk-go', 'generate', './...']);
  assert.deepEqual(plan[9].args, ['-C', 'packages/runtime-sdk-go', 'test', './...']);
  assert.ok(plan[10].args.includes('production,gtk3'));
  assert.deepEqual(plan[11].args, ['apps/client2/scripts/run-frontend-ci.mjs']);
  for (const platform of ['win32', 'darwin']) {
    const desktop = buildPlan(parseArgs(['--scope', 'client2']), [], platform);
    assert.ok(desktop.at(-1).args.includes('production'));
    assert.ok(desktop.every(step => step.command !== 'make'));
  }
  for (const scope of ['check', 'core', 'runtime', 'cli', 'ui']) {
    const expected = scope === 'check' ? 3 : scope === 'cli' ? 5 : 4;
    assert.equal(buildPlan(parseArgs(['--scope', scope])).length, expected);
  }
});

test('dry run prints the plan without recursively executing checks', () => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('./verify.mjs', import.meta.url)),
    '--scope', 'all', '--dry-run'], { encoding: 'utf8', timeout: 10000, windowsHide: true });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /check-guardrails\.mjs/);
  assert.match(result.stdout, /pr-merge-ready\.test\.mjs/);
  assert.match(result.stdout, /cargo/);
  assert.equal(result.stdout.trim().split('\n').length, 11);
});

test('pre-push mode parses defaults, rejects conflicts, and runs rust panic guard only when needed', () => {
  assert.equal(parseArgs(['--pre-push']).prePush, 'origin/main');
  assert.equal(parseArgs(['--pre-push', 'HEAD~1', '--dry-run']).prePush, 'HEAD~1');
  assert.throws(() => parseArgs(['--pre-push', '--base', 'abc']));
  assert.throws(() => parseArgs(['--pre-push', '--changed']));

  assert.equal(needsRustPanicGuard(['docs/README.md', 'scripts/verify.mjs']), false);
  assert.equal(needsRustPanicGuard(['apps/runtime/src/lib.rs']), true);
  assert.equal(needsRustPanicGuard(['scripts/check-rust-panic.mjs']), true);

  const refs = { baseSha: 'a'.repeat(40), headSha: 'b'.repeat(40) };
  const nonRustPlan = buildPlan(parseArgs(['--pre-push']), ['scripts/verify.mjs'], 'linux', refs);
  assert.equal(nonRustPlan.length, 5);
  assert.ok(nonRustPlan[3].args.includes('scripts/assemble-runtime-release-ci.test.mjs'));
  assert.ok(nonRustPlan[3].args.includes('scripts/check-line-ratchet.test.mjs'));
  assert.deepEqual(nonRustPlan[4].args, ['scripts/check-line-ratchet.mjs', '--base', refs.baseSha]);

  const rustWinPlan = buildPlan(parseArgs(['--pre-push']), ['apps/runtime/src/lib.rs'], 'win32', refs);
  assert.equal(rustWinPlan.length, 8);
  assert.deepEqual(rustWinPlan[5].args.slice(0, 5), ['build', '--locked', '--manifest-path', 'scripts/rust-panic-guard/Cargo.toml', '--target-dir']);
  assert.deepEqual(rustWinPlan[6].args, ['--test', 'scripts/check-rust-panic.test.mjs']);
  assert.ok(rustWinPlan[6].env.RESPIRE_RUST_PANIC_PARSER.endsWith(join('scripts', 'rust-panic-guard', 'target', 'debug', 'respire-rust-panic-guard.exe')));
  assert.equal(rustWinPlan[7].args[0], 'scripts/check-rust-panic.mjs');
  assert.ok(rustWinPlan[7].args[6].endsWith(join('scripts', 'rust-panic-guard', 'target', 'debug', 'respire-rust-panic-guard.exe')));

  const rustLinuxPlan = buildPlan(parseArgs(['--pre-push']), ['apps/core/src/lib.rs'], 'linux', refs);
  assert.equal(rustLinuxPlan.length, 8);
  assert.match(rustLinuxPlan[7].args[6], /respire-rust-panic-guard$/);
});

test('make check delegates to scripts/verify.mjs without duplicating test lists', () => {
  const makefile = readFileSync(fileURLToPath(new URL('../Makefile', import.meta.url)), 'utf8');
  const checkBlock = /(?:^|\r?\n)check:\r?\n((?:\t.*\r?\n?)*)/.exec(makefile)?.[1] ?? '';
  assert.equal(checkBlock.trim(), 'node scripts/verify.mjs');
  assert.doesNotMatch(makefile, /scripts\/[a-z0-9-]+\.test\.mjs/);
});
