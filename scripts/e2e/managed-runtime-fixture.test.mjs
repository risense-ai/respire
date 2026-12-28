import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readFile, readdir, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {writeManagedRuntimeInventory} from './managed-runtime-fixture.mjs';

const hash = bytes => createHash('sha256').update(bytes).digest('hex');

test('relocated managed image retains adjacent native files and authenticates every loader input', async t => {
  const root = await mkdtemp(join(tmpdir(), 'managed-native-payload-'));
  t.after(() => rm(root, {recursive: true, force: true}));
  const source = join(root, 'build');
  const bin = join(root, 'bin');
  const version = '2.0.5-dev.1';
  const installed = join(bin, 'runtime', version);
  await mkdir(source);
  await mkdir(installed, {recursive: true});
  const name = process.platform === 'win32' ? 'rsrs-runtime.exe' : 'rsrs-runtime';
  const image = join(source, name);
  const bytes = Buffer.from('synthetic Runtime image after optional debug stripping');
  await writeFile(image, bytes);
  await copyFile(image, join(installed, name));
  const native = ['libonnxruntime.so', 'libonnxruntime.so.1', 'libonnxruntime_providers_shared.so',
    'DirectML.dll', 'onnxruntime.dll', 'libonnxruntime.dylib', 'libonnxruntime.1.20.1.dylib', 'mlx.metallib'];
  for (const file of [...native, 'unrelated.dll', 'source-build.json']) {
    await writeFile(join(source, file), Buffer.from('synthetic ' + file));
  }
  await writeManagedRuntimeInventory(bin, version, bytes, image);
  assert.deepEqual((await readdir(installed)).sort(), [...native, name, 'core-runtime.json'].sort());
  const inventory = JSON.parse(await readFile(join(bin, 'runtime.json'), 'utf8'));
  const metadata = JSON.parse(inventory.release.metadata_json);
  assert.equal(inventory.sha256, hash(bytes));
  assert.equal(inventory.release.metadata_sha256, hash(inventory.release.metadata_json));
  const core = JSON.parse(await readFile(join(installed, 'core-runtime.json'), 'utf8'));
  assert.deepEqual(core.files.map(file => file.path).sort(), [name, ...native].sort());
  for (const file of metadata.files) {
    const actual = await readFile(join(installed, file.path === metadata.binary_file ? name : file.path));
    assert.equal(actual.length, file.size);
    assert.equal(hash(actual), file.sha256);
  }
  for (const file of core.files) assert.equal(hash(await readFile(join(installed, file.path))), file.sha256);
});

test('native-named directories are refused before publishing installed inventory', async t => {
  const root = await mkdtemp(join(tmpdir(), 'managed-invalid-native-'));
  t.after(() => rm(root, {recursive: true, force: true}));
  const installed = join(root, 'runtime', '2.0.5-dev.1');
  await mkdir(installed, {recursive: true});
  await mkdir(join(root, 'libonnxruntime.so.1'));
  await assert.rejects(writeManagedRuntimeInventory(root, '2.0.5-dev.1', Buffer.from('image'), join(root, 'rsrs-runtime')));
  await assert.rejects(readFile(join(root, 'runtime.json')), {code: 'ENOENT'});
});
