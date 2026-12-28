// Native synthetic fixture: Runtime owns every library read and write.
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../../test-cases/targets.mjs';
import {prepareModernReady, unlockModernReady} from '../../../test-cases/modern-ready.mjs';

const [runtimeBinary, cliBinary] = process.argv.slice(2).map(value => resolve(value));
assert(runtimeBinary && cliBinary, 'Supply compiled Runtime and CLI paths');
const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const root = await mkdtemp(join(await realpath(tmpdir()), 'respire-native-identity-'));
const env = isolatedEnv(root, await loopbackPort(), `synthetic-${randomUUID()}`);
let bootstrap;
let started = false;

async function command(binary, args, expectSuccess = true) {
  const process = ownedProcess(binary, args, {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']});
  let stdout = '', stderr = '';
  process.child.stdout.setEncoding('utf8').on('data', chunk => { stdout += chunk; });
  process.child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk; });
  try {
    const exit = await Promise.race([process.closed, delay(90_000, undefined, {ref: false}).then(() => { throw new Error('CLI deadline exceeded'); })]);
    if (expectSuccess && exit.code !== 0) {
      const current = await health().catch(() => null);
      if (current) console.error(JSON.stringify({status: current.status, store_ready: current.store_ready,
        readiness: current.readiness, credential_state: current.credential_state}));
    }
    assert.equal(exit.code === 0, expectSuccess, `${args.join(' ')} unexpected outcome: ${stdout}\n${stderr}`);
    return stdout;
  } finally { await process.stop(); }
}
const cli = (...args) => command(cliBinary, ['--json', ...args]).then(JSON.parse);

async function health() {
  const response = await fetch(`http://127.0.0.1:${env.RSRS_RPC_PORT}/v1/health`, {
    headers: {authorization: `Bearer ${env.RSRS_RPC_TOKEN}`, connection: 'close'},
    signal: AbortSignal.timeout(5000),
  });
  assert.equal(response.status, 200);
  return response.json();
}

async function stageRuntime() {
  const version = /^rsrs-runtime (\S+)$/.exec((await command(runtimeBinary, ['--version'])).trim())?.[1];
  assert(version);
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const arch = {x64: 'x86_64', arm64: 'aarch64'}[process.arch];
  const platform = {win32: 'pc-windows-msvc', linux: 'unknown-linux-gnu', darwin: 'apple-darwin'}[process.platform];
  const target = `${arch}-${platform}`, binary = `rsrs-runtime${suffix}`;
  const directory = join(env.RSRS_BIN_DIR, 'runtime', version);
  await mkdir(directory, {recursive: true});
  await copyFile(runtimeBinary, join(directory, binary));
  const bytes = await readFile(join(directory, binary)), digest = sha(bytes);
  const core = JSON.stringify({schema_version: 1, target, files: [{path: binary, sha256: digest}]});
  await writeFile(join(directory, 'core-runtime.json'), core);
  const binaryFile = `rsrs-runtime-${target}${suffix}`;
  const metadata = JSON.stringify({schema_version: 2, runtime_version: version, tag: `v${version}`,
    target_triple: target, source_commit: '1'.repeat(40), archive_file: `rsrs-runtime-${target}.tar.gz`,
    archive_sha256: '0'.repeat(64), binary_file: binaryFile, binary_sha256: digest,
    protocol_range: {minimum: 1, maximum: 1}, capabilities: {offline_keygen_handoff: '1'},
    files: [{path: binaryFile, size: bytes.length, sha256: digest},
      {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha(core)}]});
  await writeFile(join(env.RSRS_BIN_DIR, 'runtime.json'), JSON.stringify({version, sha256: digest,
    release: {metadata_json: metadata, metadata_sha256: sha(metadata)}}));
}

await withCleanup(async () => {
  await mkdir(env.RSRS_DATA_DIR);
  const fixture = await prepareModernReady(root, env, env.RSRS_RPC_TOKEN, {initialization: 'plaintext-create'});
  env.RSRS_CORE_TEST_MODE = '1';
  bootstrap = ownedProcess(runtimeBinary, ['serve', '--foreground', '--data-dir', env.RSRS_DATA_DIR,
    '--host', '127.0.0.1', '--port', env.RSRS_RPC_PORT], {cwd: root, env, stdio: ['ignore', 'ignore', 'pipe']});
  bootstrap.child.stderr.resume();
  await unlockModernReady(`http://127.0.0.1:${env.RSRS_RPC_PORT}`, bootstrap.child.pid,
    env.RSRS_DATA_DIR, fixture, env.RSRS_RPC_TOKEN, () => bootstrap.assertRunning());
  const initial = await health();
  assert.equal(initial.readiness.local, 'ready');
  const owner = initial.account_id;
  assert.notEqual(owner, sha(initial.data_dir), 'Local owner must differ from profile fallback');
  await bootstrap.stop();
  env.RSRS_BIN_DIR = join(env.RSRS_DATA_DIR, "bin");
  let staged = false;
  // A missing cloud input must never gate a locally ready startup or restart.
  env.RSRS_SUPER_FILE = join(root, 'absent-cloud-input');
  // The strict unbound env-custody format is Linux-only; do not fake it on Windows.
  const cases = ['malformed', 'legacy-v1', 'legacy-v3', 'migrated-anonymous', 'absent', ...(process.platform === 'linux' ? ['unbound'] : []), 'bound'];
  for (const cloud of cases) {
    await rm(join(env.RSRS_DATA_DIR, 'session.json'), {force: true});
    await rm(join(env.RSRS_DATA_DIR, '.rsrs-migration.json'), {force: true});
    if (cloud === 'malformed') {
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), '{malformed-cloud');
    } else if (cloud.startsWith('legacy-')) {
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), JSON.stringify({
        user: 'synthetic-legacy-user', vault_version: cloud === 'legacy-v1' ? 1 : 3,
        kdf_salt: 'synthetic-salt', wrapped_urk: 'synthetic-wrap', urk_nonce: 'synthetic-nonce',
        keyring_backend: 'unavailable-fixture', keyring_account: 'synthetic-denied',
      }));
    } else if (cloud === 'migrated-anonymous') {
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), JSON.stringify({
        vault_version: 3, kdf_salt: 'synthetic-salt', wrapped_urk: 'rsrs:v1:synthetic-wrap',
        urk_nonce: 'synthetic-nonce', keyring_account: 'legacy-0000000000000000',
        keyring_backend: 'native', legacy_secret_backend: 'native', crypto_namespace: 'rsrs:v1:',
      }));
      await writeFile(join(env.RSRS_DATA_DIR, '.rsrs-migration.json'), JSON.stringify({
        schema: 2, complete: true, source_identity: '0'.repeat(64), source: initial.data_dir,
        destination: initial.data_dir, keyring_backend: 'native', namespace_migrated: true,
        original_preserved: true,
      }));
    } else if (cloud === 'unbound') {
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), JSON.stringify({vault_version: 4,
        kdf_salt: 'synthetic-salt', wrapped_urk: 'synthetic-wrap', urk_nonce: 'synthetic-nonce',
        keyring_backend: 'env', keyring_account: 'synthetic-unused', auth_operation_id: randomUUID()}));
    } else if (cloud === 'bound') {
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), JSON.stringify({
        user: 'synthetic-cloud-owner', vault_version: 4, keyring_backend: 'env', keyring_account: 'synthetic-unused',
      }));
      assert.notEqual(owner, sha('synthetic-cloud-owner'));
    }
    // Explicit selection must work without an installed manifest.
    const managed = cloud === 'bound' || cloud === 'unbound';
    if (managed) {
      delete env.RSRS_RUNTIME_BIN;
      if (!staged) { await stageRuntime(); staged = true; }
    }
    else env.RSRS_RUNTIME_BIN = runtimeBinary;
    const originalSession = await readFile(join(env.RSRS_DATA_DIR, 'session.json')).catch(error => {
      if (error.code === 'ENOENT') return null;
      throw error;
    });
    started = true;
    await cli('runtime', 'start');
    const running = await health();
    assert.equal(running.account_id, owner);
    if (!managed) {
      const endpoint = JSON.parse(await readFile(join(env.RSRS_DATA_DIR, "runtime/endpoint.json"), "utf8"));
      assert.equal(await realpath(endpoint.image_path), await realpath(runtimeBinary));
      assert.equal(staged, false, "Explicit selection required a managed installation");
    }
    assert.equal(running.readiness.local, 'ready');
    assert.equal(running.store_ready, true);
    await cli('runtime', 'restart');
    const restarted = await health();
    assert.equal(restarted.account_id, owner);
    assert.notEqual(restarted.instance_id, running.instance_id);
    assert.equal(restarted.readiness.local, 'ready');
    await command(cliBinary, ['--json', 'runtime', 'unlock'], false);
    assert.equal((await health()).readiness.local, 'ready', 'Failed explicit cloud unlock changed local readiness');
    if (originalSession) assert.deepEqual(await readFile(join(env.RSRS_DATA_DIR, 'session.json')), originalSession,
      'Local startup/restart changed retained cloud metadata');
    if (cloud === 'bound') {
      await cli('logout', '--full');
      const loggedOut = await health();
      assert.equal(loggedOut.account_id, owner);
      assert.equal(loggedOut.readiness.local, 'ready');
      await assert.rejects(readFile(join(env.RSRS_DATA_DIR, 'session.json')), {code: 'ENOENT'});
    }
    await cli('runtime', 'stop');
    started = false;
    if (cloud === "bound") {
      const library = join(env.RSRS_DATA_DIR, "rsrs.db");
      const renamedLibrary = join(env.RSRS_DATA_DIR, "onememory.db");
      const originalDatabase = sha(await readFile(library));
      await rename(library, renamedLibrary);
      try {
        await command(cliBinary, ["--json", "--direct", "metadata", "status"], false);
        await command(cliBinary, ["--json", "runtime", "start"], false);
        assert.equal(sha(await readFile(renamedLibrary)), originalDatabase);
        await assert.rejects(readFile(library), {code: "ENOENT"});
      } finally { await rename(renamedLibrary, library); }
      await writeFile(join(env.RSRS_DATA_DIR, "session.json"), "{malformed-cloud");
      await cli("--direct", "metadata", "status");
      await cli("agent-config");
      started = true;
      await cli("metadata", "status");
      assert.equal((await health()).account_id, owner);
      assert.equal((await health()).readiness.local, "ready");
      await cli("runtime", "stop");
      started = false;
      await rm(join(env.RSRS_DATA_DIR, "session.json"));
      console.log("OBSERVED offline metadata/agent-config and completed-recovery status ignore malformed cloud; changed database selection rejected");
    }
    console.log(`OBSERVED native CLI start/restart local=ready cloud=${cloud} invalid-cloud-file=ignored explicit-unlock=rejected owner=stable`);
  }
}, async () => {
  if (started) await cli('runtime', 'stop');
  await bootstrap?.stop();
  await rm(root, {recursive: true, force: true, maxRetries: 3});
});
