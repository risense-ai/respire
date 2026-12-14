#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const scopes = ['check', 'core', 'runtime', 'cli', 'client2', 'ui'];
const testFiles = ['check-docs', 'check-runtime-identity-flags', 'bump-version', 'release-notes', 'dev-stack', 'publish-cli-npm', 'verify', 'pr-merge-ready'];
const prePushExtraTestFiles = ['check-zero-cjk', 'check-line-ratchet', 'component-release-plan', 'assemble-component-ci', 'assemble-runtime-release-ci', 'assemble-component-release', 'check-core-dependencies'];

export function parseArgs(args) {
  const options = { scope: 'check', base: null, changed: null, prePush: null, dryRun: false };
  let explicitScope = false;
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === '--dry-run') options.dryRun = true;
    else if (arg === '--base' || arg === '--scope') {
      const value = args[++i];
      if (!value || value.startsWith('-')) throw new Error(`${arg} requires a value`);
      if (arg === '--base') options.base = value;
      else {
        if (![...scopes, 'all'].includes(value)) throw new Error(`Unknown scope: ${value}`);
        options.scope = value;
        explicitScope = true;
      }
    } else if (arg === '--changed') {
      options.changed = args[i + 1] && !args[i + 1].startsWith('-') ? args[++i] : 'origin/main';
    } else if (arg === '--pre-push') {
      options.prePush = args[i + 1] && !args[i + 1].startsWith('-') ? args[++i] : 'origin/main';
    } else throw new Error(`Unknown argument: ${arg}`);
  }
  if (explicitScope && options.changed) throw new Error('--scope and --changed are mutually exclusive');
  if (options.prePush && (options.base || options.changed)) {
    throw new Error('--pre-push cannot be combined with --base or --changed');
  }
  return options;
}

export function scopesForPaths(paths) {
  const affected = new Set(['check']);
  for (const value of paths) {
    const name = value.replaceAll('\\', '/');
    for (const scope of ['core', 'runtime', 'cli', 'client2']) {
      if (name.startsWith(`apps/${scope}/`)) affected.add(scope);
    }
    if (name.startsWith('apps/client2/')) affected.add('ui');
    if (name.startsWith('packages/runtime-sdk-go/')) affected.add('client2');
    if (name.startsWith('packages/runtime-sdk-rs/')) affected.add('cli');
    if (name.startsWith('packages/runtime-sdk-ts/')) affected.add('ui');
    if (name.startsWith('contracts/runtime-api/')) {
      for (const scope of ['runtime', 'cli', 'client2']) affected.add(scope);
    }
    if (name.startsWith('contracts/core-abi/')) {
      for (const scope of ['core', 'runtime']) affected.add(scope);
    }
  }
  return scopes.filter(scope => affected.has(scope));
}

export function needsRustPanicGuard(paths) {
  return paths.some(value => {
    const name = value.replaceAll('\\', '/');
    return /\.rs$/i.test(name) || name.startsWith('scripts/rust-panic-guard/')
      || /^scripts\/check-rust-panic(\.test)?\.mjs$/.test(name);
  });
}

export function buildPlan(options, paths = [], platform = process.platform, refs = null) {
  const selected = options.changed ? scopesForPaths(paths)
    : options.scope === 'all' ? scopes : ['check', options.scope];
  const plan = [
    { command: process.execPath, args: ['scripts/check-guardrails.mjs'] },
    { command: process.execPath, args: ['scripts/check-docs.mjs'] },
    { command: process.execPath, args: ['--test', ...testFiles.map(name => `scripts/${name}.test.mjs`)] },
  ];
  if (options.base) plan.push({ command: process.execPath,
    args: ['scripts/check-line-ratchet.mjs', '--base', options.base] });
  if (options.prePush) {
    const baseRef = refs?.baseSha ?? options.prePush;
    plan.push({
      command: process.execPath,
      args: ['--test', ...prePushExtraTestFiles.map(name => `scripts/${name}.test.mjs`)],
    });
    plan.push({ command: process.execPath, args: ['scripts/check-line-ratchet.mjs', '--base', baseRef] });
    if (needsRustPanicGuard(paths)) {
      const parserName = platform === 'win32' ? 'respire-rust-panic-guard.exe' : 'respire-rust-panic-guard';
      const targetDir = join(root, 'scripts', 'rust-panic-guard', 'target');
      const parserPath = join(targetDir, 'debug', parserName);
      plan.push({
        command: 'cargo',
        args: ['build', '--locked', '--manifest-path', 'scripts/rust-panic-guard/Cargo.toml', '--target-dir', targetDir],
      });
      plan.push({
        command: process.execPath,
        args: ['--test', 'scripts/check-rust-panic.test.mjs'],
        env: { RESPIRE_RUST_PANIC_PARSER: parserPath },
      });
      plan.push({
        command: process.execPath,
        args: ['scripts/check-rust-panic.mjs', '--base', baseRef, '--head', refs?.headSha ?? 'HEAD', '--parser', parserPath],
      });
    }
  }
  for (const scope of new Set(selected)) {
    if (scope === 'core') plan.push({ command: 'cargo', args: ['test', '--locked', '--manifest-path', 'apps/core/Cargo.toml'] });
    if (scope === 'runtime') plan.push({ command: 'cargo', args: ['test', '--locked', '--manifest-path',
      'apps/runtime/Cargo.toml', '--workspace', '--lib', '--tests', '--bins'] });
    if (scope === 'cli') plan.push(
      { command: 'cargo', args: ['test', '--locked', '--manifest-path', 'packages/runtime-sdk-rs/Cargo.toml'] },
      { command: 'cargo', args: ['test', '--locked', '--workspace'], cwd: 'apps/cli' },
    );
    if (scope === 'client2') plan.push(
      { command: 'go', args: ['-C', 'packages/runtime-sdk-go', 'generate', './...'] },
      { command: 'go', args: ['-C', 'packages/runtime-sdk-go', 'test', './...'] },
      { command: 'go', args: ['-C', 'apps/client2', 'test', '-tags', platform === 'linux' ? 'production,gtk3' : 'production', './...'] },
    );
    if (scope === 'ui') plan.push({ command: process.execPath, args: ['apps/client2/scripts/run-frontend-ci.mjs'] });
  }
  return plan;
}

export function changedPaths(base, cwd = root, head = null) {
  if (head) {
    const result = spawnSync('git', ['diff', '--name-only', '-z', base, head, '--'],
      { cwd, encoding: 'utf8', windowsHide: true });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(result.stderr || 'git diff failed');
    return result.stdout.split('\0').filter(Boolean);
  }
  const paths = new Set();
  for (const args of [['diff', '--name-only', '-z', base, '--'],
    ['ls-files', '--others', '--exclude-standard', '-z', '--']]) {
    const result = spawnSync('git', args, { cwd, encoding: 'utf8', windowsHide: true });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(result.stderr || `git ${args[0]} failed`);
    for (const path of result.stdout.split('\0').filter(Boolean)) paths.add(path);
  }
  return [...paths];
}

function gitOutput(args, cwd = root) {
  const result = spawnSync('git', args, { cwd, encoding: 'utf8', windowsHide: true });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(result.stderr || `git ${args[0]} failed`);
  return result.stdout.trim();
}

function run() {
  const options = parseArgs(process.argv.slice(2));
  let refs = null;
  let paths = [];
  if (options.prePush) {
    const baseSha = gitOutput(['merge-base', options.prePush, 'HEAD']);
    const headSha = gitOutput(['rev-parse', 'HEAD']);
    refs = { baseSha, headSha };
    paths = changedPaths(baseSha, root, headSha);
  } else if (options.changed) {
    paths = changedPaths(options.changed);
  }
  for (const step of buildPlan(options, paths, process.platform, refs)) {
    console.log(`${step.cwd ? `(in ${step.cwd}) ` : ''}${[step.command, ...step.args].map(value => JSON.stringify(value)).join(' ')}`);
    if (options.dryRun) continue;
    const result = spawnSync(step.command, step.args, {
      cwd: step.cwd ? fileURLToPath(new URL(`${step.cwd}/`, new URL('../', import.meta.url))) : root,
      env: step.env ? { ...process.env, ...step.env } : process.env,
      stdio: 'inherit', windowsHide: true,
    });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(`Verification failed: ${step.command} (exit ${result.status}, signal ${result.signal})`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { run(); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
