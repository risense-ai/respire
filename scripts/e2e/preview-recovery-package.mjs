import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {createHash} from 'node:crypto';
import {chmod, lstat, mkdir, mkdtemp, readFile, readdir, writeFile} from 'node:fs/promises';
import {basename, dirname, join, resolve} from 'node:path';
import {promisify} from 'node:util';
import {archiveArgs, archiveTool, safePath} from '../../apps/runtime/scripts/runtime-release-smoke-helpers.mjs';
import {assertNativePE} from '../../apps/runtime/scripts/runtime-native-release-platform.mjs';
import {verifyPreviewRecovery} from './preview-recovery-process.mjs';

const execute = promisify(execFile);
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const [manifestArgument, expectedSource, cliArgument, receiptArgument, mode] = process.argv.slice(2);
assert(mode === undefined || mode === '--identity-only', 'Unknown package rehearsal mode');
assert.match(expectedSource ?? '', /^[a-f0-9]{40}$/, 'Supply the independently selected artifact source SHA');
const manifestPath = resolve(manifestArgument);
const receiptPath = resolve(receiptArgument);
const manifestBytes = await readFile(manifestPath);
const manifest = JSON.parse(manifestBytes);
assert.equal(manifest.schema_version, 2);
assert.equal(manifest.source_commit, expectedSource, 'Package source differs from the requested candidate');
const targets = {
  'x86_64-pc-windows-msvc': ['win32', 'x64'], 'aarch64-pc-windows-msvc': ['win32', 'arm64'],
  'x86_64-unknown-linux-gnu': ['linux', 'x64'], 'aarch64-unknown-linux-gnu': ['linux', 'arm64'],
  'x86_64-apple-darwin': ['darwin', 'x64'], 'aarch64-apple-darwin': ['darwin', 'arm64'],
};
assert.deepEqual(targets[manifest.target_triple], [process.platform, process.arch], 'Require the actual native package host');
const image = `rsrs-runtime-${manifest.target_triple}${process.platform === 'win32' ? '.exe' : ''}`;
assert.equal(manifest.binary_file, image);
assert.equal(manifest.archive_file, `rsrs-runtime-${manifest.target_triple}.tar.gz`);
assert.equal(basename(manifestPath), `runtime-build-${manifest.target_triple}.json`);
const archive = join(dirname(manifestPath), manifest.archive_file);
assert.equal(hash(await readFile(archive)), manifest.archive_sha256, 'Archive hash mismatch');
assert.deepEqual(manifest.protocol_range, {minimum: 1, maximum: 1});
assert.equal(manifest.capabilities.business_executor, '1');
assert.equal(manifest.capabilities.mcp_server, '1');
assert(Array.isArray(manifest.files) && manifest.files.length > 0 && manifest.files.length <= 4096);
const expected = new Map();
for (const entry of manifest.files) {
  assert(safePath(entry.path) && !expected.has(entry.path.toLowerCase()), 'Invalid or duplicate package path');
  assert.match(entry.sha256, /^[a-f0-9]{64}$/);
  assert(Number.isSafeInteger(entry.size) && entry.size >= 0);
  expected.set(entry.path.toLowerCase(), entry);
}
assert.equal(expected.get(image.toLowerCase())?.sha256, manifest.binary_sha256);
const tar = archiveTool(process.platform, process.env.SystemRoot);
const {stdout: names} = await execute(tar, archiveArgs('-tzf', manifest.archive_file),
  {cwd: dirname(archive), maxBuffer: 2 << 20});
const seen = new Set();
for (const raw of names.trim().split(/\r?\n/)) {
  const name = raw.replace(/^\.\//, '').replace(/\/$/, '');
  if (!name || name === '.') continue;
  assert(safePath(name) && !seen.has(name.toLowerCase()), 'Unsafe or duplicate archive member');
  seen.add(name.toLowerCase());
  assert(expected.has(name.toLowerCase()) || [...expected.keys()].some(file => file.startsWith(name.toLowerCase() + '/')));
}
const {stdout: listing} = await execute(tar, archiveArgs('-tvzf', manifest.archive_file),
  {cwd: dirname(archive), maxBuffer: 2 << 20});
for (const line of listing.trim().split(/\r?\n/)) {
  assert(/^[d-]/.test(line) && !line.includes(' -> ') && !line.includes(' link to '), 'Reject archive links or special files');
}
await mkdir(dirname(receiptPath), {recursive: true});
const root = await mkdtemp(join(dirname(receiptPath), 'verified-payload-'));
await execute(tar, archiveArgs('-xzf', manifest.archive_file, root), {cwd: dirname(archive)});
const actual = [];
async function verify(directory, prefix = '') {
  for (const entry of await readdir(directory, {withFileTypes: true})) {
    const name = prefix + entry.name;
    const path = join(directory, entry.name);
    const info = await lstat(path);
    if (info.isDirectory()) await verify(path, name + '/');
    else {
      assert(info.isFile() && !info.isSymbolicLink() && info.nlink === 1);
      const pin = expected.get(name.toLowerCase());
      assert(pin, 'Unmanifested extracted package file');
      assert.equal(info.size, pin.size);
      assert.equal(hash(await readFile(path)), pin.sha256, name);
      actual.push(name.toLowerCase());
    }
  }
}
await verify(root);
assert.deepEqual(actual.sort(), [...expected.keys()].sort(), 'Exact package inventory mismatch');
const binary = join(root, image);
await chmod(binary, 0o700);
if (process.platform === 'win32') assertNativePE(binary, process.arch);
const identity = {class: 'verified-native-package', source: expectedSource, target: manifest.target_triple,
  manifest: manifestPath, manifestSha256: hash(manifestBytes), archive: manifest.archive_file,
  archiveSha256: manifest.archive_sha256, binarySha256: manifest.binary_sha256,
  verifiedFiles: actual.length, version: manifest.runtime_version};
await writeFile(receiptPath + '.identity.json', JSON.stringify(identity, null, 2) + '\n');
if (mode === '--identity-only') {
  await writeFile(receiptPath, JSON.stringify({result: 'UNTESTED', reason: 'identity-only verification', identity}, null, 2) + '\n');
} else {
  const result = await verifyPreviewRecovery(binary, resolve(cliArgument),
    {source: expectedSource, identity, receipt: receiptPath});
  console.log(result.result + ' PACKAGED PREVIEW PROCESS RECOVERY');
}
