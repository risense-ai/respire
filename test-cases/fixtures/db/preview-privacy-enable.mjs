// Native host maintenance on an owned synthetic profile, never a deployed attestation.
import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {chmod, copyFile, mkdir, readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {promisify} from 'node:util';
import {assertBinary} from '../../targets.mjs';
import {sha256} from './preview-privacy-source.mjs';

const execute = promisify(execFile);

export async function enablePrivacyMetadata(cli, binary, env, fixture, mode, inventory) {
  await assertBinary(cli, 'host CLI');
  assert(['isolated', 'controlled_writers'].includes(mode));
  // Reuse scripts/e2e/headless-credentials.mjs's synthetic managed-install recipe.
  env.RSRS_BIN_DIR = join(env.RSRS_DATA_DIR, 'bin');
  const options = {cwd: env.HOME, env, windowsHide: true, timeout: 60000, maxBuffer: 1024 * 1024};
  const version = /^rsrs-runtime (\S+)\s*$/.exec((await execute(binary, ['--version'], options)).stdout)?.[1];
  assert(version, 'Expected Runtime version');
  const arch = {x64: 'x86_64', arm64: 'aarch64'}[process.arch];
  const platform = {win32: 'pc-windows-msvc', darwin: 'apple-darwin', linux: 'unknown-linux-gnu'}[process.platform];
  assert(arch && platform);
  const triple = arch + '-' + platform;
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const name = 'rsrs-runtime' + suffix;
  const asset = 'rsrs-runtime-' + triple + suffix;
  const directory = join(env.RSRS_BIN_DIR, 'runtime', version);
  await mkdir(directory, {recursive: true});
  await copyFile(binary, join(directory, name));
  if (process.platform !== 'win32') await chmod(join(directory, name), 0o700);
  const bytes = await readFile(binary);
  const digest = sha256(bytes);
  const core = JSON.stringify({schema_version: 1, target: triple, files: [{path: name, sha256: digest}]});
  await writeFile(join(directory, 'core-runtime.json'), core);
  const metadata = JSON.stringify({schema_version: 2, runtime_version: version, tag: 'v' + version,
    target_triple: triple, source_commit: '1'.repeat(40), archive_file: 'rsrs-runtime-' + triple + '.tar.gz',
    archive_sha256: '0'.repeat(64), binary_file: asset, binary_sha256: digest,
    protocol_range: {minimum: 1, maximum: 1}, capabilities: {offline_keygen_handoff: '1'},
    files: [{path: asset, size: bytes.length, sha256: digest},
      {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha256(core)}]});
  await writeFile(join(env.RSRS_BIN_DIR, 'runtime.json'), JSON.stringify({version, sha256: digest,
    release: {metadata_json: metadata, metadata_sha256: sha256(metadata)}}));
  const args = ['--direct', '--json', 'metadata', 'enable', '--mode', mode];
  if (mode === 'controlled_writers') {
    const review = {operator: 'p409 automated synthetic fixture operator; no deployed baseline assertion',
      upgraded_writers: 'Only these contract-one fixture images and owned profiles; planned additional profiles use the same images and receive their own enable receipt: ' + JSON.stringify(inventory),
      disconnected_old_clients: 'No unlisted or pre-contract-one client has this disposable account or owned profile credentials.',
      reconciled_offline_writes: 'Only inventoried pending records in the owned profiles and subsequent oracle-managed synthetic seeds exist; no external/offline writer participates.'};
    const path = join(env.HOME, 'synthetic-deployment-review.json');
    await writeFile(path, JSON.stringify(review), {flag: 'wx', mode: 0o600});
    args.push('--deployment-review', path);
  }
  let result;
  try {
    result = await execute(cli, args, {...options, env: {...env, RSRS_SUPER: fixture.superPassword}});
  } catch (error) {
    const diagnostic = String(error.stderr || error.stdout || error.message).replace(/A3-[0-9a-f-]+/gi, '[synthetic factor redacted]');
    throw new Error('Native metadata enable failed: ' + diagnostic.slice(0, 2000));
  }
  const receipt = JSON.parse(result.stdout);
  assert.equal(receipt.status, 'ok', JSON.stringify(receipt));
  assert.equal(receipt.details.receipt.enabled, true);
  assert.equal(receipt.details.receipt.deployment.mode, mode);
  assert.equal(receipt.details.deployment_assurance, 'operator_attestation_only');
  assert.equal(receipt.details.old_client_access_enforced, false);
  assert(receipt.details.receipt.backup.id);
  return {mode, details: receipt.details, cli_sha256: sha256(await readFile(cli)), runtime_sha256: digest,
    synthetic_installation: true, deployed_equivalence: 'UNTESTED'};
}
