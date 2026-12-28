// Synthetic installed inventory shared by native CLI and privacy fixtures.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {writeFile} from 'node:fs/promises';
import {join} from 'node:path';

export async function writeManagedRuntimeInventory(binDirectory, version, bytes) {
  const arch = {x64: 'x86_64', arm64: 'aarch64'}[process.arch];
  const platform = {win32: 'pc-windows-msvc', darwin: 'apple-darwin', linux: 'unknown-linux-gnu'}[process.platform];
  assert(arch && platform, 'Expected a compiled Runtime target');
  const triple = `${arch}-${platform}`;
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const name = `rsrs-runtime${suffix}`;
  const asset = `rsrs-runtime-${triple}${suffix}`;
  const sha256 = value => createHash('sha256').update(value).digest('hex');
  const digest = sha256(bytes);
  const core = JSON.stringify({schema_version: 1, target: triple, files: [{path: name, sha256: digest}]});
  await writeFile(join(binDirectory, 'runtime', version, 'core-runtime.json'), core);
  const metadata = JSON.stringify({schema_version: 2, runtime_version: version, tag: 'v' + version,
    target_triple: triple, source_commit: '1'.repeat(40), archive_file: 'rsrs-runtime-' + triple + '.tar.gz',
    archive_sha256: '0'.repeat(64), binary_file: asset, binary_sha256: digest,
    protocol_range: {minimum: 1, maximum: 1}, capabilities: {offline_keygen_handoff: '1'},
    files: [{path: asset, size: bytes.length, sha256: digest},
      {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha256(core)}]});
  await writeFile(join(binDirectory, 'runtime.json'), JSON.stringify({version, sha256: digest,
    release: {metadata_json: metadata, metadata_sha256: sha256(metadata)}}));
  return digest;
}
