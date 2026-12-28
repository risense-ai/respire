// Synthetic installed inventory shared by native CLI and privacy fixtures.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {copyFile, readFile, readdir, writeFile} from 'node:fs/promises';
import {dirname, join} from 'node:path';

export async function writeManagedRuntimeInventory(binDirectory, version, bytes, runtimeBinary) {
  const arch = {x64: 'x86_64', arm64: 'aarch64'}[process.arch];
  const platform = {win32: 'pc-windows-msvc', darwin: 'apple-darwin', linux: 'unknown-linux-gnu'}[process.platform];
  assert(arch && platform, 'Expected a compiled Runtime target');
  const triple = `${arch}-${platform}`;
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const name = `rsrs-runtime${suffix}`;
  const asset = `rsrs-runtime-${triple}${suffix}`;
  const sha256 = value => createHash('sha256').update(value).digest('hex');
  const digest = sha256(bytes);
  const installed = join(binDirectory, 'runtime', version);
  const native = /^(?:DirectML\.dll|onnxruntime(?:_providers_[A-Za-z0-9_]+)?\.dll|libonnxruntime(?:\.so(?:\.[0-9]+)*|(?:\.[0-9]+)*\.dylib|_providers_[A-Za-z0-9_]+\.(?:so|dylib))|mlx\.metallib)$/;
  const files = [];
  for (const entry of await readdir(dirname(runtimeBinary), {withFileTypes: true})) {
    if (!native.test(entry.name)) continue;
    assert(entry.isFile(), 'Managed Runtime native resource must be a regular file');
    const path = join(installed, entry.name);
    await copyFile(join(dirname(runtimeBinary), entry.name), path);
    const resource = await readFile(path);
    files.push({path: entry.name, size: resource.length, sha256: sha256(resource)});
  }
  const core = JSON.stringify({schema_version: 1, target: triple,
    files: [{path: name, sha256: digest}, ...files.map(({path, sha256}) => ({path, sha256}))]});
  await writeFile(join(installed, 'core-runtime.json'), core);
  const metadata = JSON.stringify({schema_version: 2, runtime_version: version, tag: 'v' + version,
    target_triple: triple, source_commit: '1'.repeat(40), archive_file: 'rsrs-runtime-' + triple + '.tar.gz',
    archive_sha256: '0'.repeat(64), binary_file: asset, binary_sha256: digest,
    protocol_range: {minimum: 1, maximum: 1}, capabilities: {offline_keygen_handoff: '1'},
    files: [{path: asset, size: bytes.length, sha256: digest}, ...files,
      {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha256(core)}]});
  await writeFile(join(binDirectory, 'runtime.json'), JSON.stringify({version, sha256: digest,
    release: {metadata_json: metadata, metadata_sha256: sha256(metadata)}}));
  return digest;
}
