import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {copyFileSync, linkSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, unlinkSync, utimesSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, win32} from 'node:path';
import {gunzipSync} from 'node:zlib';
import {stageRuntime} from './stage-runtime-release.mjs';
import {stageRuntimeCargo} from './stage-runtime-cargo.mjs';
import {archiveTool, nativeRealpath} from './runtime-release-smoke-helpers.mjs';

const hash = value => createHash('sha256').update(value).digest('hex');
const v = '2.0.0-dev.31';
const target = 'x86_64-pc-windows-msvc';
function fixture(t) {
  const root = nativeRealpath(mkdtempSync(join(tmpdir(), 'runtime-stage-test-')));
  t.after(() => rmSync(root, {recursive: true, force: true}));
  if (process.platform === 'win32') assert.equal(nativeRealpath(win32.toNamespacedPath(root)), root);
  function file(name, content) {
    const path = join(root, name);
    mkdirSync(dirname(path), {recursive: true});
    writeFileSync(path, content);
    return path;
  }
  const lock = `[[package]]\nname = "respire_runtime"\nversion = "${v}"\n`;
  file('apps/runtime/Cargo.lock', lock);
  file('apps/runtime/runtime/Cargo.toml', `[package]\nversion = "${v}"\n`);
  file('apps/core/LICENSE', 'test license bytes');
  for (const name of ["DirectML-LICENSE-CODE.txt","DirectML-LICENSE.txt","DirectML-ThirdPartyNotices.txt","libstdc++-COPYING.RUNTIME.txt","libstdc++-COPYING3.txt","mlx-LICENSE.txt","mlx-c-LICENSE.txt","mlx-rs-LICENSE-APACHE.txt","mlx-rs-LICENSE-MIT.txt","mlx-rs-NOTICE.txt","onnxruntime-LICENSE.txt","onnxruntime-ThirdPartyNotices.txt"]) file('apps/core/third-party/' + name, name);
  file('apps/core/third-party/UNTRACKED.txt', 'not part of payload');
  const binary = file('release/rsrs-runtime.exe', 'fixture binary');
  const resource = file('release/DirectML.dll', 'fixture directml');
  const receipt = {mode: 'in_repository_source', target, core_source_sha256: '1'.repeat(64),
    runtime_cargo_lock_sha256: hash(lock), ort_public_archive_sha256: null,
    runtime_files: {'DirectML.dll': hash('fixture directml')}};
  const buildReceipt = file('release/build/respire_core_sdk-a/out/source-build.json', JSON.stringify(receipt));
  return {args: {root, tag: 'runtime-v' + v, source: '2'.repeat(40), target, build: dirname(binary),
    buildReceipt, outputParent: root}, binary, resource, receipt};
}

test('ships only the exact verified payload, in reproducible plain ustar', async t => {
  const {args,binary} = fixture(t);
  const first = (await stageRuntime(args)).directory;
  utimesSync(binary, 1234567, 1234567);
  const second = (await stageRuntime(args)).directory;
  const asset = 'rsrs-runtime-' + target;
  const names = [asset + '.exe', asset + '.tar.gz', 'runtime-build-' + target + '.json'].sort();
  assert.deepEqual(readdirSync(first).sort(), names);
  for (const name of names) assert.deepEqual(readFileSync(join(first,name)), readFileSync(join(second,name)));
  const archive = join(first, asset + '.tar.gz');
  const report = JSON.parse(readFileSync(join(first, 'runtime-build-' + target + '.json')));
  assert.equal(report.archive_sha256, hash(readFileSync(archive)));
  assert.equal(report.tag, 'v' + v);
  const tar = archiveTool(process.platform, process.env.SystemRoot);
  const files = execFileSync(tar, ['-tzf', asset + '.tar.gz'], {cwd: first, encoding: 'utf8'}).trim().split(/\r?\n/);
  assert.deepEqual(files, report.files.map(file => file.path));
  assert(!files.some(file => file.includes('UNTRACKED')));
  const unpack = gunzipSync(readFileSync(archive));
  assert.equal(unpack.subarray(257, 262).toString(), 'ustar');
  assert(unpack.subarray(-1024).every(value => value === 0));
  const root = join(args.root,'unpack');
  mkdirSync(root);
  execFileSync(tar,['-xzf', asset + '.tar.gz','-C',root],{cwd:first});
  for (const file of report.files) {
    const bytes = readFileSync(join(root,file.path)); assert.equal(bytes.length,file.size); assert.equal(hash(bytes),file.sha256);
  }
  assert.deepEqual(readFileSync(join(root,asset + '.exe')), readFileSync(binary));
  const core = JSON.parse(readFileSync(join(root,'core-runtime.json')));
  assert.deepEqual(core.files, report.files.filter(f => !['core-runtime.json',asset+'.exe'].includes(f.path))
    .map(({path,sha256})=>({path,sha256})));
});

test('wrong target, version, receipt or pinned bytes cannot produce a batch', async t => {
  const {args,resource,receipt} = fixture(t);
  await assert.rejects(stageRuntime({...args,target:'unsupported'}), /Unknown Runtime target/);
  await assert.rejects(stageRuntime({...args,tag:'runtime-v1.0.0'}), /manifest version differs/);
  writeFileSync(args.buildReceipt,JSON.stringify({...receipt,runtime_files:{'../foreign.dll':'b'.repeat(64)}}));
  await assert.rejects(stageRuntime(args), /Unknown native resource/);
  writeFileSync(args.buildReceipt,JSON.stringify(receipt));
  writeFileSync(resource,'mutated');
  await assert.rejects(stageRuntime(args), /differs from source-build pin/);
  assert.deepEqual(readdirSync(args.outputParent).sort(), ['apps','release']);
});

test('a byte-copied Cargo image passes without accepting a hardlinked input', async t => {
  const {args, binary} = fixture(t);
  const cargoDeps = join(args.root, 'cargo-deps-image.exe');
  linkSync(binary, cargoDeps);
  assert.equal(lstatSync(binary).nlink, 2);
  await assert.rejects(stageRuntime(args), /Invalid bounded regular build file/);
  assert.deepEqual(readdirSync(args.outputParent).sort(), ['apps', 'cargo-deps-image.exe', 'release']);
  unlinkSync(binary);
  copyFileSync(cargoDeps, binary);
  assert.equal(lstatSync(binary).nlink, 1);
  const batch = await stageRuntime(args);
  const staged = join(batch.directory, 'rsrs-runtime-' + target + '.exe');
  assert.deepEqual(readFileSync(staged), readFileSync(cargoDeps));
  assert.equal(lstatSync(staged).nlink, 1);
});

for (const buildProfile of ['release', 'debug']) test(`Cargo ${buildProfile} adapter normalizes the hardlinked image and rejects ambiguous logs`, async t => {
  const {args, binary, resource} = fixture(t);
  const targetDir = join(args.root, 'target');
  const profile = join(targetDir, target, buildProfile);
  const out = join(profile, 'build', 'respire_core_sdk-a', 'out');
  mkdirSync(out, {recursive: true});
  const executable = join(profile, 'rsrs-runtime.exe');
  linkSync(binary, executable);
  copyFileSync(resource, join(profile, 'DirectML.dll'));
  copyFileSync(args.buildReceipt, join(out, 'source-build.json'));
  const log = join(args.root, 'cargo.jsonl');
  const artifact = {reason: 'compiler-artifact', target: {name: 'rsrs-runtime', kind: ['bin']}, executable};
  const script = {reason: 'build-script-executed', out_dir: out};
  const done = {reason: 'build-finished', success: true};
  const writeLog = (...events) => writeFileSync(log, events.map(value => JSON.stringify(value)).join('\r\n'));
  const pack = () => stageRuntimeCargo({...args, targetDir, cargoLog: log, buildProfile});
  writeLog(script, artifact, done);
  const result = await pack();
  const staged = join(result.directory, 'rsrs-runtime-' + target + '.exe');
  assert.deepEqual(readFileSync(staged), readFileSync(executable));
  assert.equal(lstatSync(executable).nlink, 2);
  assert.equal(lstatSync(staged).nlink, 1);

  writeLog(script, script, artifact, done);
  await assert.rejects(pack(), /sole Core receipt/);
  writeLog(script, {...artifact, executable: binary}, done);
  await assert.rejects(pack(), /sole Runtime image/);
  writeLog(script, artifact, {...done, success: false});
  await assert.rejects(pack(), /successful Cargo build/);
  writeLog(script, artifact, done);
  writeFileSync(join(profile, 'DirectML.dll'), 'tampered');
  await assert.rejects(pack(), /original checksum/);
  assert.equal(readdirSync(args.root).filter(name => name.startsWith('runtime-build-')).length, 1);
  assert(!readdirSync(args.root).some(name => name.startsWith('runtime-cargo-image-')));
});

test('both six-argument staging commands package non-Intel inputs from a clean checkout', t => {
  const {args, binary, resource} = fixture(t);
  const scripts = join(args.root, 'apps/runtime/scripts');
  mkdirSync(scripts, {recursive: true});
  mkdirSync(join(args.root, 'scripts'));
  for (const name of ['stage-runtime-release.mjs', 'stage-runtime-cargo.mjs']) {
    copyFileSync(new URL(name, import.meta.url), join(scripts, name));
  }
  copyFileSync(new URL('../../../scripts/component-release-plan.mjs', import.meta.url),
    join(args.root, 'scripts/component-release-plan.mjs'));
  const git = (...argv) => execFileSync('git', argv, {cwd: args.root, encoding: 'utf8'}).trim();
  git('init', '-q');
  git('add', 'apps', 'scripts');
  git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
    '-c', 'commit.gpgsign=false', 'commit', '-qm', 'test fixture');
  const source = git('rev-parse', 'HEAD');
  const targetDir = join(args.root, 'target');
  const profile = join(targetDir, target, 'release');
  const out = join(profile, 'build/respire_core_sdk-a/out');
  mkdirSync(out, {recursive: true});
  const executable = join(profile, 'rsrs-runtime.exe');
  copyFileSync(binary, executable);
  copyFileSync(resource, join(profile, 'DirectML.dll'));
  copyFileSync(args.buildReceipt, join(out, 'source-build.json'));
  const log = join(args.root, 'cargo.jsonl');
  writeFileSync(log, [
    {reason: 'compiler-artifact', target: {name: 'rsrs-runtime', kind: ['bin']}, executable},
    {reason: 'build-script-executed', out_dir: out}, {reason: 'build-finished', success: true},
  ].map(entry => JSON.stringify(entry)).join('\n'));
  for (const [name, input, receipt] of [
    ['stage-runtime-release.mjs', args.build, args.buildReceipt],
    ['stage-runtime-cargo.mjs', targetDir, log],
  ]) {
    const invoke = triple => execFileSync(process.execPath,
      [join(scripts, name), args.tag, source, triple, input, receipt, args.outputParent],
      {cwd: args.root, encoding: 'utf8', stdio: 'pipe'});
    const batch = JSON.parse(invoke(target));
    assert.equal(batch.source, source);
    assert.deepEqual(readFileSync(join(batch.directory, 'rsrs-runtime-' + target + '.exe')), readFileSync(binary));
    assert.throws(() => invoke('x86_64-apple-darwin'), error =>
      error.status === 1 && error.stderr.includes('Intel staging requires the verified provider'));
  }
});

test('refuses staging e2e-loopback-mirror builds or manifests without leaving a batch', async t => {
  const {args, binary} = fixture(t);
  writeFileSync(binary, 'synthetic runtime binary +e2e-loopback-mirror\0');
  await assert.rejects(stageRuntime(args), /Refusing to stage e2e-loopback-mirror build/);
  assert.deepEqual(readdirSync(args.outputParent).sort(), ['apps', 'release']);

  writeFileSync(binary, 'fixture binary');
  const manifestPath = join(args.root, 'apps/runtime/runtime/Cargo.toml');
  writeFileSync(manifestPath, `[package]\nversion = "${v}"\n\n[features]\ndefault = ["e2e-loopback-mirror"]\n`);
  await assert.rejects(stageRuntime(args), /must not enable e2e-loopback-mirror/);
  assert.deepEqual(readdirSync(args.outputParent).sort(), ['apps', 'release']);
});
