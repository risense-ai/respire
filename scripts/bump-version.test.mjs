import assert from 'node:assert/strict';
import fs from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { bumpComponentVersion } from './bump-version.mjs';

const runtime = 'apps/runtime/runtime/Cargo.toml';
const runtimeLock = 'apps/runtime/Cargo.lock';
const cli = 'apps/cli/cli/Cargo.toml';
const cliLock = 'apps/cli/Cargo.lock';
const manifest = 'apps/cli/npm/artifact-manifest.json';
const client2 = 'apps/client2/main.go';
const script = fileURLToPath(new URL('./bump-version.mjs', import.meta.url));
const files = {
  [runtime]: '[package]\nname = "respire_runtime"\nversion = "1.2.3-dev.4"\n\n[dependencies]\nversion = "9.8.7"\n',
  [cli]: '[package]\nname = "respire"\nversion = "1.2.3-dev.4"\n',
  [runtimeLock]: '# Generated lock\nversion = 4\n\n[[package]]\nname = "other"\nversion = "9.8.7"\n\n[[package]]\nname = "respire_runtime"\nversion = "1.2.3-dev.4"\ndependencies = ["other"]\n',
  [cliLock]: 'version = 4\n\n[[package]]\nname = "respire"\nversion = "1.2.3-dev.4"\n\n[[package]]\nname = "respire_core"\nversion = "9.8.7"\n',
  [manifest]: '{\n  "schemaVersion": 1,\n  "cliVersion": "1.2.3-dev.4",\n  "targets": []\n}\n',
  [client2]: 'package main\n\nvar version = "1.2.3-dev.4"\nvar otherVersion = "9.8.7"\n',
};

function fixture(t, newline = '\n', bom = '') {
  const root = fs.mkdtempSync(join(tmpdir(), 'respire-bump-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const write = (path, body) => {
    fs.mkdirSync(dirname(join(root, path)), { recursive: true });
    fs.writeFileSync(join(root, path), body);
  };
  for (const [path, body] of Object.entries(files)) write(path, bom + body.replaceAll('\n', newline));
  const read = path => fs.readFileSync(join(root, path), 'utf8');
  const snapshot = () => Object.fromEntries(Object.keys(files).map(path => [path, read(path)]));
  return { root, write, read, snapshot };
}

for (const [component, paths] of Object.entries({ runtime: [runtime, runtimeLock], cli: [cli, cliLock, manifest], client2: [client2] })) {
  for (const version of ['0.0.0', '3.4.5', '3.4.5-dev.0', '3.4.5-dev.12']) {
    test(`${component} updates only its version markers to ${version}`, t => {
      const f = fixture(t);
      const before = f.snapshot();
      const result = bumpComponentVersion({ root: f.root, component, version });
      assert.deepEqual(result.files, paths);
      for (const path of Object.keys(files)) {
        assert.equal(f.read(path), paths.includes(path) ? before[path].replace('1.2.3-dev.4', version) : before[path]);
      }
      assert.deepEqual(bumpComponentVersion({ root: f.root, component, version }).files, []);
      assert.equal(fs.readdirSync(dirname(join(f.root, paths[0]))).some(name => name.includes('.bump-')), false);
    });
  }
}

test('dry run validates everything without writing', t => {
  const f = fixture(t);
  const before = f.snapshot();
  const result = bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7', dryRun: true });
  assert.deepEqual(result, { component: 'cli', version: '5.6.7', dryRun: true, files: [cli, cliLock, manifest] });
  assert.deepEqual(f.snapshot(), before);
});

test('preserves CRLF, BOM, comments, spacing and file permissions', t => {
  const f = fixture(t, '\r\n', '\uFEFF');
  f.write(cli, '\uFEFF[package]\r\nname = "respire"\r\nversion\t=  "1.2.3-dev.4" # Keep this comment\r\n');
  if (process.platform !== 'win32') fs.chmodSync(join(f.root, cli), 0o640);
  const before = f.snapshot();
  bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' });
  for (const path of [cli, cliLock, manifest]) assert.equal(f.read(path), before[path].replace('1.2.3-dev.4', '5.6.7'));
  if (process.platform !== 'win32') assert.equal(fs.statSync(join(f.root, cli)).mode & 0o777, 0o640);
});

test('rejects unsupported components and malformed versions without writes', t => {
  const f = fixture(t);
  const before = f.snapshot();
  for (const component of ['core', '__proto__', '', undefined]) {
    assert.throws(() => bumpComponentVersion({ root: f.root, component, version: '1.2.3' }), /Component/);
  }
  for (const version of ['', 'v1.2.3', '01.2.3', '1.02.3', '1.2.03', '1.2.3-dev.01', '1.2',
    '1.2.3-beta.1', '1.2.3+build', '1.2.3-dev.-1', '1.2.3\n', ' 1.2.3', null, 123]) {
    assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version }), /SemVer/);
  }
  assert.deepEqual(f.snapshot(), before);
});

for (const [path, body] of [
  [runtime, '[dependencies]\nversion = "1.2.3"\n'],
  [runtime, files[runtime] + '\n[package]\nversion = "1.2.3"\n'],
  [runtimeLock, files[runtimeLock].replace('name = "respire_runtime"', 'name = "absent"')],
  [runtimeLock, files[runtimeLock] + '\n[[package]]\nname = "respire_runtime"\nversion = "1.2.3"\n'],
  [cli, files[cli].replace('version = "1.2.3-dev.4"', 'version.workspace = true')],
  [cliLock, files[cliLock].replace('1.2.3-dev.4', 'broken')],
  [cliLock, files[cliLock].replace('version = "1.2.3-dev.4"', 'version = "1.2.3"\nversion = "4.5.6"')],
  [manifest, '{"targets":[]}'],
  [manifest, '{"cliVersion": "1.2.3", "cliVersion": "4.5.6"}'],
  [manifest, '{"cliVersion":"1.2.3","cli\\u0056ersion":"1.2.3"}'],
  [manifest, '{broken json'],
  [client2, 'package main\n'],
  [client2, files[client2] + 'var version = "4.5.6"\n'],
  [client2, files[client2].replace('1.2.3-dev.4', 'broken')],
]) {
  test(`refuses malformed or ambiguous markers: ${path} ${body.slice(0, 35)}`, t => {
    const f = fixture(t);
    f.write(path, body);
    const before = f.snapshot();
    const component = path.startsWith('apps/runtime/') ? 'runtime' : path.startsWith('apps/cli/') ? 'cli' : 'client2';
    for (const dryRun of [false, true]) {
      assert.throws(() => bumpComponentVersion({ root: f.root, component, version: '5.6.7', dryRun }));
      assert.deepEqual(f.snapshot(), before);
    }
  });
}

test('missing last target leaves earlier files untouched', t => {
  const f = fixture(t);
  fs.unlinkSync(join(f.root, manifest));
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), /ENOENT/);
  assert.equal(f.read(cli), files[cli]);
  assert.equal(f.read(cliLock), files[cliLock]);
});

test('rejects non-files and invalid UTF-8 without changing earlier targets', t => {
  const f = fixture(t);
  fs.unlinkSync(join(f.root, manifest));
  fs.mkdirSync(join(f.root, manifest));
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), /regular file/);
  f.write(cliLock, Buffer.from([0xff]));
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), /UTF-8/);
  assert.equal(f.read(cli), files[cli]);
});

test('rolls back earlier replacements and removes staged files on rename failure', t => {
  const f = fixture(t);
  const before = f.snapshot();
  const rename = fs.renameSync;
  t.mock.method(fs, 'renameSync', (source, target) => {
    if (target === join(f.root, cliLock) && !source.endsWith('.bak')) throw new Error('Injected rename failure');
    return rename(source, target);
  });
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), /Injected rename failure/);
  assert.deepEqual(f.snapshot(), before);
  for (const path of [cli, cliLock, manifest]) {
    assert.equal(fs.readdirSync(dirname(join(f.root, path))).some(name => name.includes('.bump-')), false);
  }
});

test('staging failure leaves all targets unchanged', t => {
  const f = fixture(t);
  const before = f.snapshot();
  const write = fs.writeFileSync;
  t.mock.method(fs, 'writeFileSync', (path, ...args) => {
    if (path.startsWith(join(f.root, cliLock) + '.bump-')) throw new Error('Injected staging failure');
    return write(path, ...args);
  });
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), /Injected staging failure/);
  assert.deepEqual(f.snapshot(), before);
});

test('updates a top-level JSON version separated from its key by a newline', t => {
  const f = fixture(t);
  f.write(manifest, '{"cliVersion":\n"1.2.3","metadata":{"version":"9.8.7"}}');
  bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' });
  assert.equal(f.read(manifest), '{"cliVersion":\n"5.6.7","metadata":{"version":"9.8.7"}}');
});

for (const key of ['cliVersion', 'cli\\u0056ersion']) {
  test(`updates only the top-level ${key} with nested version keys present`, t => {
    const f = fixture(t);
    const original = `{"${key}":\n"1.2.3","metadata":{"cliVersion":"9.8.7"},"items":[{"cliVersion":"8.7.6"}]}`;
    f.write(manifest, original);
    bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' });
    assert.equal(f.read(manifest), original.replace('1.2.3', '5.6.7'));
    assert.deepEqual(bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }).files, []);
    assert.equal(f.read(manifest), original.replace('1.2.3', '5.6.7'));
  });
}

test('reports commit, rollback and cleanup failures together and retains recovery bytes', t => {
  const f = fixture(t);
  const rename = fs.renameSync;
  const remove = fs.rmSync;
  t.mock.method(fs, 'renameSync', (source, target) => {
    if (target === join(f.root, cliLock)) throw new Error('Injected commit failure');
    if (source.endsWith('.bak')) throw new Error('Injected rollback failure');
    return rename(source, target);
  });
  t.mock.method(fs, 'rmSync', (path, options) => {
    if (path.startsWith(join(f.root, cli) + '.bump-')) throw new Error('Injected cleanup failure');
    return remove(path, options);
  });
  assert.throws(() => bumpComponentVersion({ root: f.root, component: 'cli', version: '5.6.7' }), error => {
    assert.ok(error instanceof AggregateError);
    assert.match(error.message, /Injected commit failure/);
    assert.match(error.message, /Rollback failed; original retained at/);
    assert.match(error.message, /Cleanup failed/);
    return true;
  });
  const directory = dirname(join(f.root, cli));
  const backup = fs.readdirSync(directory).find(name => name.endsWith('.bak'));
  assert.ok(backup);
  assert.equal(fs.readFileSync(join(directory, backup), 'utf8'), files[cli]);
  for (const path of [cliLock, manifest]) {
    assert.equal(fs.readdirSync(dirname(join(f.root, path))).some(name => name.includes('.bump-')), false);
  }
  t.mock.restoreAll();
});

test('CLI supports root paths with spaces, dry run, and real updates', t => {
  const f = fixture(t);
  const root = join(f.root, 'root with spaces');
  fs.renameSync(join(f.root, 'apps'), join(f.root, 'saved-apps'));
  fs.mkdirSync(root);
  fs.renameSync(join(f.root, 'saved-apps'), join(root, 'apps'));
  for (const dryRun of [true, false]) {
    const result = spawnSync(process.execPath, [script, 'client2', '7.8.9', '--root', root, ...(dryRun ? ['--dry-run'] : [])], { encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(JSON.parse(result.stdout).dryRun, dryRun);
    assert.equal(fs.readFileSync(join(root, client2), 'utf8'), dryRun ? files[client2] : files[client2].replace('1.2.3-dev.4', '7.8.9'));
  }
});

test('CLI defaults to cwd and reports bad arguments with nonzero status', t => {
  const f = fixture(t);
  const result = spawnSync(process.execPath, [script, 'client2', '7.8.9', '--dry-run'], { cwd: f.root, encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr);
  for (const args of [[], ['cli'], ['core', '1.2.3'], ['cli', 'bad'], ['cli', '1.2.3', '--root'],
    ['cli', '1.2.3', '--other'], ['cli', '1.2.3', '--dry-run', '--dry-run'],
    ['cli', '1.2.3', '--root', f.root, '--root', f.root]]) {
    const failure = spawnSync(process.execPath, [script, ...args], { cwd: f.root, encoding: 'utf8' });
    assert.equal(failure.status, 1);
    assert.ok(failure.stderr.trim());
    assert.equal(failure.stdout, '');
  }
  assert.deepEqual(f.snapshot(), files);
});
