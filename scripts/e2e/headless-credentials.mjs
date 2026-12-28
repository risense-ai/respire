import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {chmod, copyFile, mkdir, mkdtemp, readFile, readdir, realpath, rm, stat, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {assertBinary, isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../test-cases/targets.mjs';

const windows = process.platform === 'win32';
const linux = process.platform === 'linux';
const suffix = windows ? '.exe' : '';
const MAX_MANAGED_BINARY_BYTES = 256 * 1024 * 1024;
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

async function command(binary, args, env) {
  const timeout = AbortSignal.timeout(90_000);
  const process = ownedProcess(binary, args, {
    cwd: env.HOME, env, stdio: ['ignore', 'pipe', 'pipe'], signal: timeout,
  });
  let stdout = '';
  let stderr = '';
  process.child.stdout.setEncoding('utf8').on('data', chunk => { stdout += chunk; });
  process.child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk; });
  const {code, signal} = await process.closed;
  return {code, signal, stdout, stderr, timedOut: timeout.aborted};
}

function checkExit(result, label) {
  const redact = text => text.replace(/A3-[0-9a-f-]+/gi, '[redacted]').trim();
  const diagnostic = `stdout: ${redact(result.stdout)}\nstderr: ${redact(result.stderr)}`;
  assert(!result.timedOut, `${label} timed out after 90000ms (signal=${result.signal}): ${diagnostic}`);
  assert(result.code === 0, `${label} failed (exit=${result.code}, signal=${result.signal}): ${diagnostic}`);
}

function summary(result) {
  try {
    return JSON.parse(result.stdout).summary;
  } catch {
    throw new Error('Expected a CLI JSON result');
  }
}

async function stageRuntime(runtimeBinary, env) {
  const result = await command(runtimeBinary, ['--version'], env);
  checkExit(result, 'Runtime version');
  const version = /^rsrs-runtime (\d+\.\d+\.\d+(?:-[\w.-]+)?)$/.exec(result.stdout.trim())?.[1];
  assert(version, 'Expected a managed Runtime version');
  const arch = {x64: 'x86_64', arm64: 'aarch64'}[process.arch];
  const platform = {win32: 'pc-windows-msvc', darwin: 'apple-darwin', linux: 'unknown-linux-gnu'}[process.platform];
  assert(arch && platform, 'Expected a compiled Runtime target');
  const triple = `${arch}-${platform}`;
  const binary = `rsrs-runtime${suffix}`;
  const binaryFile = `rsrs-runtime-${triple}${suffix}`;
  const directory = join(env.RSRS_BIN_DIR, 'runtime', version);
  await mkdir(directory, {recursive: true});
  const staged = join(directory, binary);
  await copyFile(runtimeBinary, staged);
  if (!windows) await chmod(staged, 0o700);
  if (linux && (await stat(staged)).size > MAX_MANAGED_BINARY_BYTES) {
    checkExit(await command("strip", ["--strip-debug", staged], env), "strip debug Runtime");
  }
  const bytes = await readFile(staged);
  assert(bytes.length > 0 && bytes.length <= MAX_MANAGED_BINARY_BYTES);
  const digest = sha256(bytes);
  const core = JSON.stringify({schema_version: 1, target: triple, files: [{path: binary, sha256: digest}]});
  await writeFile(join(directory, 'core-runtime.json'), core);

  // Local fixture for the installed schema-2 inventory, with no archive download.
  const metadata = JSON.stringify({
    schema_version: 2, runtime_version: version, tag: `v${version}`, target_triple: triple,
    source_commit: '1'.repeat(40), archive_file: `rsrs-runtime-${triple}.tar.gz`, archive_sha256: '0'.repeat(64),
    binary_file: binaryFile, binary_sha256: digest, protocol_range: {minimum: 1, maximum: 1},
    capabilities: {offline_keygen_handoff: '1'},
    files: [{path: binaryFile, size: bytes.length, sha256: digest},
      {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha256(core)}],
  });
  await writeFile(join(env.RSRS_BIN_DIR, 'runtime.json'), JSON.stringify({
    version, sha256: digest, release: {metadata_json: metadata, metadata_sha256: sha256(metadata)},
  }));
}

async function checkCustodyClean(env) {
  const custody = await readdir(join(env.RSRS_DATA_DIR, 'runtime', 'autostart', '.env-custody'))
    .catch(error => { if (error.code === 'ENOENT') return []; throw error; });
  assert.deepEqual(custody, [], 'Completed handoff retained temporary credential custody');
}

async function verifyCase(runtimeBinary, cliBinary, noKeyring) {
  const port = await loopbackPort();
  const root = await mkdtemp(join(await realpath(tmpdir()), 'respire-headless-'));
  // isolatedEnv drops D-Bus, GNOME keyring and all inherited Respire overrides and credentials.
  const env = isolatedEnv(root, port, `e2e-${randomUUID()}`);
  env.RSRS_BIN_DIR = join(env.RSRS_DATA_DIR, 'bin');
  env.RSRS_M3_DIR = join(root, 'empty-models');
  env.RSRS_NO_AUTOSYNC = '1';
  env.RSRS_CORE_TEST_MODE = '1';
  const cli = (...args) => command(cliBinary, ['--json', ...args], env);
  await withCleanup(async () => {
    await mkdir(env.RSRS_M3_DIR);
    await stageRuntime(runtimeBinary, env);
    let started = false;
    await withCleanup(async () => {
      const generated = await cli('keygen', ...(noKeyring ? ['--no-keyring'] : []));
      checkExit(generated, `keygen (${noKeyring ? "--no-keyring" : "auto"})`);
      const secret = summary(generated)?.super;
      assert(typeof secret === 'string' && /^A3-(?:[0-9a-f]{6}-){5}[0-9a-f]{6}$/i.test(secret), 'Missing generated Super Key');
      const text = await readFile(join(env.RSRS_DATA_DIR, 'session.json'), 'utf8');
      assert(!text.includes(secret), 'Session retained a plaintext Super Key');
      const session = JSON.parse(text);
      for (const field of ['super', 'super_password', 'password', 'pass', 'secret', 'secret_key']) {
        assert(!Object.hasOwn(session, field), `Session retained a plaintext ${field} field`);
      }
      if (noKeyring) {
        assert(session.keyring_backend === 'env', 'Explicit keyring opt-out must record env custody');
      } else {
        const warnings = {kernel: 'using volatile kernel keyring', env: 'using headless env mode'};
        const backend = session.keyring_backend;
        assert(Object.hasOwn(warnings, backend), 'Headless Linux keygen must record kernel or env custody');
        assert(generated.stderr.includes(warnings[backend]), 'Headless Linux keygen must warn about its selected backend');
      }
      const file = join(root, 'super.secret');
      await writeFile(file, `${secret}\n`, {mode: 0o600, flag: 'wx'});
      started = true;
      checkExit(await cli('runtime', 'start'), 'runtime start');
      const status = await cli('runtime', 'status');
      checkExit(status, 'runtime status');
      assert(summary(status)?.runtime?.store_ready === true, 'Headless Runtime store remained locked');
      await checkCustodyClean(env);
      if (noKeyring || session.keyring_backend === 'env') {
        env.RSRS_SUPER_FILE = file;
      }
      const unlocked = await cli('runtime', 'unlock');
      checkExit(unlocked, 'explicit cloud credential unlock');
      assert.equal(summary(unlocked)?.credential_state, 'available');
      delete env.RSRS_SUPER_FILE;
      checkExit(await cli('runtime', 'stop'), 'runtime stop');
      started = false;
      await checkCustodyClean(env);
      if (noKeyring || session.keyring_backend === 'env') {
        await chmod(file, 0o644);
        env.RSRS_SUPER_FILE = file;
        started = true;
        checkExit(await cli('runtime', 'start'), 'keyless restart with unavailable cloud input');
        const rejected = await cli('runtime', 'unlock');
        assert(!`${rejected.stdout}\n${rejected.stderr}`.includes(secret), 'Runtime echoed the Super Key on rejection');
        assert(!rejected.timedOut && Number.isInteger(rejected.code) && rejected.code !== 0 &&
          /RSRS_SUPER_FILE permissions are too open/.test(rejected.stdout + rejected.stderr),
        'Cloud credential use must reject a group/world-readable Super Key file');
        const local = await cli('runtime', 'status');
        checkExit(local, 'local status after rejected cloud unlock');
        assert.equal(summary(local)?.runtime?.store_ready, true);
      }
    }, async () => {
      delete env.RSRS_SUPER_FILE;
      const stopped = await cli('runtime', 'stop');
      if (started) {
        checkExit(stopped, 'runtime stop');
        await checkCustodyClean(env);
      }
      delete env.RSRS_SUPER;
    });
  }, () => rm(root, {recursive: true, force: true}));
}

async function verifyNonLinuxRejected(runtimeBinary, cliBinary) {
  const root = await mkdtemp(join(await realpath(tmpdir()), 'respire-headless-rejected-'));
  const env = isolatedEnv(root, await loopbackPort(), `e2e-${randomUUID()}`);
  env.RSRS_BIN_DIR = join(env.RSRS_DATA_DIR, 'bin');
  await withCleanup(async () => {
    await stageRuntime(runtimeBinary, env);
    for (const noKeyring of [true, false]) {
      const requestEnv = {...env, ...(noKeyring ? {} : {RSRS_NO_KEYRING: '1'})};
      const result = await command(cliBinary, ['--json', 'keygen', ...(noKeyring ? ['--no-keyring'] : [])], requestEnv);
      assert(!result.timedOut && Number.isInteger(result.code) && result.code !== 0 &&
        /supported only on Linux/i.test(result.stdout + result.stderr),
      'Non-Linux headless keygen must reject the flag and environment opt-out');
      for (const path of [join(env.RSRS_DATA_DIR, 'session.json'),
        join(env.RSRS_DATA_DIR, 'runtime', 'autostart', '.env-custody'),
        join(env.RSRS_DATA_DIR, 'runtime', 'autostart', 'maintenance.json'),
        join(env.RSRS_DATA_DIR, 'runtime', 'autostart', 'offline-keygen.json')]) {
        await assert.rejects(stat(path), {code: 'ENOENT'}, 'Rejected keygen created session, env custody, or maintenance state');
      }
    }
  }, () => rm(root, {recursive: true, force: true}));
}

export async function verifyHeadlessCredentials(runtimeBinary, cliBinary) {
  await Promise.all([assertBinary(runtimeBinary, 'Runtime'), assertBinary(cliBinary, 'CLI')]);
  if (linux) {
    await verifyCase(runtimeBinary, cliBinary, true);
    await verifyCase(runtimeBinary, cliBinary, false);
  } else {
    await verifyNonLinuxRejected(runtimeBinary, cliBinary);
  }
}
