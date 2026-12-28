import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {dirname, join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {stageRuntimeCargo} from '../../apps/runtime/scripts/stage-runtime-cargo.mjs';
import {nativeRealpath} from '../../apps/runtime/scripts/runtime-release-smoke-helpers.mjs';

const [target, targetArgument, logArgument, outputArgument, source] = process.argv.slice(2);
assert.equal(process.argv.length, 7,
  'Usage: preview-recovery-stage.mjs <target> <cargo-target-dir> <cargo-json-log> <private-output> <source-sha>');
const root = nativeRealpath(resolve(dirname(fileURLToPath(import.meta.url)), '../..'));
const git = (...args) => execFileSync('git', args, {cwd: root, encoding: 'utf8'}).trim();
assert.match(source, /^[a-f0-9]{40}$/);
assert.equal(git('rev-parse', 'HEAD'), source, 'Package source must match checkout');
assert.equal(git('status', '--porcelain', '--untracked-files=no'), '', 'Tracked checkout must be clean');
const manifest = await readFile(join(root, 'apps/runtime/runtime/Cargo.toml'), 'utf8');
const version = /^version = "([^"]+)"/m.exec(manifest)?.[1];
assert(version, 'Runtime version missing');
await mkdir(resolve(outputArgument), {recursive: true});
const outputParent = nativeRealpath(resolve(outputArgument));
const intelProvider = target === 'x86_64-apple-darwin'
  ? nativeRealpath(process.env.RESPIRE_INTEL_PROVIDER) : undefined;
const batch = await stageRuntimeCargo({root, tag: `runtime-v${version}`, source, target,
  targetDir: nativeRealpath(resolve(targetArgument)), cargoLog: nativeRealpath(resolve(logArgument)),
  outputParent, buildProfile: 'debug', intelProvider});
const manifestPath = join(batch.directory, `runtime-build-${target}.json`);
if (process.platform === 'linux') {
  const dynamic = execFileSync('readelf', ['-d', join(batch.directory, `rsrs-runtime-${target}`)], {encoding: 'utf8'});
  const searchPaths = dynamic.split('\n').filter(line => /\((?:RPATH|RUNPATH)\)/.test(line));
  assert.equal(searchPaths.length, 1, 'Require one packaged ELF loader search path');
  assert.match(searchPaths[0], /\[\$ORIGIN\]$/, 'Packaged ELF must resolve its adjacent native sidecars');
}
await writeFile(join(outputParent, 'package-provenance.json'), JSON.stringify({
  source, buildProfile: 'debug', producer: 'stageRuntimeCargo', manifest: manifestPath,
  workflow: process.env.GITHUB_WORKFLOW_REF ?? null, workflowSha: process.env.GITHUB_WORKFLOW_SHA ?? null,
  runId: process.env.GITHUB_RUN_ID ?? null, runAttempt: process.env.GITHUB_RUN_ATTEMPT ?? null,
}, null, 2) + '\n', {flag: 'wx'});
console.log(manifestPath);
