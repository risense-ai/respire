import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {createHash} from 'node:crypto';
import {copyFile, readFile, realpath, writeFile} from 'node:fs/promises';
import {dirname, join, resolve} from 'node:path';
import {hostname} from 'node:os';
import {DatabaseSync} from 'node:sqlite';
import {setTimeout as delay} from 'node:timers/promises';
import {promisify} from 'node:util';
import {fileURLToPath} from 'node:url';
import {unlockBody} from '../../test-cases/modern-ready.mjs';
import {assertBinary, loopbackPort, ownedProcess, startupDiagnostics} from '../../test-cases/targets.mjs';
import {assertConverted, call, goldenSnapshot, listBackups, withGoldenFixture} from './golden-db-upgrade.mjs';

const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const execute = promisify(execFile);

async function waitFor(check, description, timeout = 30_000) {
  const deadline = performance.now() + timeout;
  while (performance.now() < deadline) {
    const value = await check();
    if (value) return value;
    await delay(20);
  }
  throw new Error('Timed out waiting for ' + description);
}

async function start(binary, fixture, receipt) {
  const {root, env, token} = fixture;
  const port = await loopbackPort();
  assert.notEqual(port, 18363);
  const base = `http://127.0.0.1:${port}`;
  const runtime = ownedProcess(binary,
    ['serve', '--foreground', '--host', '127.0.0.1', '--port', String(port), '--data-dir', env.RSRS_DATA_DIR],
    {cwd: root, env: {...env, RSRS_RPC_PORT: String(port)}, stdio: ['ignore', 'pipe', 'pipe']});
  const diagnostic = startupDiagnostics(runtime.child);
  let startupError = '';
  runtime.child.stderr.on('data', chunk => { startupError = (startupError + chunk.toString()).slice(-8192); });
  const processReceipt = {pid: runtime.child.pid, port, profile: env.RSRS_DATA_DIR,
    started: new Date().toISOString(), stopOwner: 'preview-recovery-process.mjs', stop: 'PENDING'};
  receipt.processes.push(processReceipt);
  async function stop(interrupt = false) {
    if (interrupt) {
      runtime.assertRunning();
      assert(runtime.child.kill('SIGKILL'), 'Owned Runtime kill must succeed');
    }
    await runtime.stop();
    Object.assign(processReceipt, {stop: interrupt ? 'SIGKILL_AND_JOIN' : 'STOP_AND_JOIN',
      code: runtime.child.exitCode, signal: runtime.child.signalCode, stopped: new Date().toISOString()});
  }
  try {
    const health = await waitFor(async () => {
      runtime.assertRunning();
      let endpoint;
      try { endpoint = JSON.parse(await readFile(join(env.RSRS_DATA_DIR, 'runtime/endpoint.json'), 'utf8')); }
      catch (error) { if (error.code === 'ENOENT') return; throw error; }
      if (endpoint.pid !== runtime.child.pid) return;
      assert.equal(endpoint.url, base);
      const response = await call(base, token, '/v1/health');
      assert.equal(response.status, 200);
      const h = response.data;
      assert.equal(h.pid, runtime.child.pid);
      assert.equal(h.instance_id, endpoint.instance_id);
      assert.equal(await realpath(h.data_dir), await realpath(env.RSRS_DATA_DIR));
      if (h.status !== 'starting') return h;
    }, 'owned Runtime health');
    return {base, health, runtime, stop};
  } catch (error) {
    await stop();
    const message = startupError.replaceAll(token, '[transport-token]');
    throw new Error(`Runtime startup failed (${diagnostic()}): ${error.message}\n${message}`, {cause: error});
  }
}

async function unlock(run, fixture) {
  const {env, synthetic, token} = fixture;
  assert.equal(run.health.readiness.local, 'locked');
  assert(run.health.capabilities.includes('library.migrate.v1'));
  const blockedRead = await call(run.base, token, '/v1/memories/' + fixture.row.id);
  assert.equal(blockedRead.status, 503, 'Pending/legacy health must not admit business reads');
  const blockedWrite = await call(run.base, token, '/v1/memories', {content: 'must remain blocked'});
  assert.equal(blockedWrite.status, 503, 'Pending/legacy health must not admit business writes');
  const response = await call(run.base, token, '/api/runtime/unlock',
    unlockBody(env.RSRS_DATA_DIR, run.health, synthetic));
  assert.equal(response.status, 200, JSON.stringify(response.data));
  assert.equal(response.data.store_ready, false);
}

function migrate(run, fixture) {
  const h = run.health;
  return call(run.base, fixture.token, '/v1/library/migrate',
    {instance_id: h.instance_id, generation: h.generation, data_dir: h.data_dir});
}

async function interrupt(binary, fixture, receipt) {
  const before = goldenSnapshot(fixture.path);
  const reader = new DatabaseSync(fixture.path);
  let pending, run;
  try {
    assert.equal(reader.prepare('PRAGMA journal_mode=DELETE').get().journal_mode, 'delete');
    run = await start(binary, fixture, receipt);
    await unlock(run, fixture);
    reader.exec('BEGIN');
    assert.equal(reader.prepare('PRAGMA user_version').get().user_version, before.version);
    reader.prepare('SELECT count(*) FROM memories').get();
    const began = performance.now();
    // This reader prevents the writer's commit. It does not pause Runtime before migration.
    pending = migrate(run, fixture).then(result => ({result}), error => ({error}));
    const backup = await waitFor(async () => {
      run.runtime.assertRunning();
      const backups = (await listBackups(fixture.path)).filter(name => name.includes('.bak-pre-v2-'));
      if (!backups.length) return;
      assert.equal(backups.length, 1);
      const path = join(dirname(fixture.path), backups[0]);
      assert.deepEqual(goldenSnapshot(path), before, 'Published backup must contain the complete original generation');
      return path;
    }, 'published pre-conversion backup');
    // BEGIN IMMEDIATE must fail while the Runtime writer and our read transaction coexist.
    const probe = new DatabaseSync(fixture.path);
    try { assert.throws(() => probe.exec('BEGIN IMMEDIATE'), /locked|busy/i); }
    finally { probe.close(); }
    assert.equal(reader.prepare('PRAGMA user_version').get().user_version, before.version);
    await run.stop(true);
    reader.exec('ROLLBACK');
    assert.deepEqual(goldenSnapshot(fixture.path), before, 'Killed conversion must roll back all source changes');
    assert.deepEqual(goldenSnapshot(backup), before, 'Original recovery generation must survive process death');
    await writeFile(join(fixture.root, 'interruption-manifest.json'), JSON.stringify(before, null, 2) + '\n');
    receipt.interruption = {result: 'PASS', boundary: 'published-backup / writer-active / legacy-reader-pinned',
      elapsedMs: performance.now() - began, source: fixture.path, backup,
      sourceManifestSha256: hash(JSON.stringify(before)), backupSha256: hash(await readFile(backup))};
    return {before, backup};
  } finally {
    reader.close();
    if (run && run.runtime.child.exitCode === null && run.runtime.child.signalCode === null) await run.stop();
    if (pending) await pending;
  }
}

async function invoke(cli, run, fixture, ...args) {
  const {env, root, token} = fixture;
  const {stdout, stderr} = await execute(cli, ['--client-only', '--json', ...args], {
    cwd: root, env: {...env, RSRS_RPC_PORT: String(new URL(run.base).port), RSRS_NO_AUTOSTART: '1',
      RSRS_NO_UPDATE_CHECK: '1'}, windowsHide: true, timeout: 30_000});
  assert(!stdout.includes(token) && !stderr.includes(token), 'CLI must not echo transport credentials');
  const reply = JSON.parse(stdout);
  assert.equal(reply.status, 'ok', stdout);
  return reply;
}

export function assertPendingCaptures(queue, original, expected) {
  assert.equal(original.length, 1, 'The pinned Golden contains exactly one original operation');
  assert.equal(queue.length, 4, 'Exactly original, create, edit and delete operations must survive');
  assert.equal(new Set(queue.map(row => row.op_id)).size, 4);
  assert.deepEqual(queue.find(row => row.op_id === original[0].op_id), original[0], 'Original pending bytes and identity');
  const created = queue.filter(row => row.id === expected.createdId)
    .sort((a, b) => Number(BigInt(a.seq.integer) - BigInt(b.seq.integer)));
  assert.equal(created.length, 2);
  assert.equal(created[0].parent_op_id, null);
  assert.equal(created[1].parent_op_id, created[0].op_id);
  const deleted = queue.filter(row => row.id === expected.deletedId && row.deleted.integer === '1');
  assert.equal(deleted.length, 1);
  assert.equal(deleted[0].parent_op_id, original[0].op_id);
  for (const [row, payload, clock, tombstone] of [
    [created[0], expected.createdPayload, expected.createdPayload.updated_at, '0'],
    [created[1], expected.editedPayload, expected.editedPayload.updated_at, '0'],
    [deleted[0], expected.deletedPayload, expected.deletedClock, '1'],
  ]) {
    assert.equal(row.state, 'unsealed');
    assert.equal(row.user, 'fixture');
    assert.equal(row.updated_at, clock);
    assert.equal(row.deleted.integer, tombstone);
    assert.deepEqual(JSON.parse(Buffer.from(row.local_payload.blob, 'hex').toString('utf8')), payload);
  }
  const deletionTime = Date.parse(expected.deletedClock);
  assert(deletionTime > Date.parse(original[0].updated_at), 'Deletion clock must advance its previous version');
  // These surrounding responses use the same Runtime clock as DELETE.
  assert(deletionTime >= Date.parse(expected.createdPayload.updated_at)
    && deletionTime <= Date.parse(expected.editedPayload.updated_at), 'Deletion clock must match its service request order');
}

async function preserve(binary, cli, fixture, original, receipt) {
  if (!original) original = {before: goldenSnapshot(fixture.path)};
  let run = await start(binary, fixture, receipt);
  try {
    await unlock(run, fixture);
    const response = await migrate(run, fixture);
    assert.equal(response.status, 200, JSON.stringify(response.data));
    if (!original.backup) original.backup = join(dirname(fixture.path), (await listBackups(fixture.path))[0]);
    assertConverted(fixture.path, original.before, 'pending');
    const convertedQueue = goldenSnapshot(fixture.path).tables.sync_outbox.rows;
    const request = async (method, path, expected, body) => {
      const response = await fetch(run.base + '/v1/' + path, {method, redirect: 'error',
        signal: AbortSignal.timeout(30_000), headers: {authorization: 'Bearer ' + fixture.token,
          'content-type': 'application/json', connection: 'close'}, body: body === undefined ? undefined : JSON.stringify(body)});
      assert.equal(response.status, expected);
      return expected === 204 ? undefined : response.json();
    };
    const payload = {content: 'offline created \u2603', title: 'Recovery fixture', project: 'preview',
      category: 'context', tags: ['recovery', 'offline'], importance: 'important'};
    // Runtime's device annotation comes from this host; request contents and clocks have independent expectations.
    const staticHost = await readFile('/etc/hostname', 'utf8').then(value => value.trim()).catch(() => '');
    const device = (staticHost || hostname()) + '/' + ({win32: 'win', darwin: 'mac', linux: 'linux'}[process.platform]);
    const created = await request('POST', 'memories', 201, payload);
    for (const [key, value] of Object.entries(payload)) assert.deepEqual(created[key], value);
    const deleteStarted = Date.now();
    await request('DELETE', 'memories/' + fixture.row.id, 204);
    const deleteFinished = Date.now();
    const edited = await request('PATCH', 'memories/' + created.id, 200,
      {content: 'offline edited\n' + 'body '.repeat(256), title: 'Edited fixture'});
    const {operation_id: editOperation, ...editedRecord} = edited;
    assert.equal(typeof editOperation, 'string');
    assert.equal(edited.id, created.id);
    assert.equal(edited.content, 'offline edited\n' + 'body '.repeat(256));
    await request('GET', 'memories/' + fixture.row.id, 404);
    assert.deepEqual(await request('GET', 'memories/' + edited.id, 200), editedRecord);
    const committed = goldenSnapshot(fixture.path);
    const snapshot = (await invoke(cli, run, fixture, 'snapshot', 'create', '--note', '#411 process recovery')).details;
    const destination = join(fixture.root, 'separate-restored-generation');
    const restored = await invoke(cli, run, fixture, 'snapshot', 'restore-detached', snapshot.id, '--destination', destination);
    assert.equal(restored.summary.action, 'restored_detached');
    const path = join(destination, 'detached.db');
    assert.equal(await realpath(restored.details.path), await realpath(path));
    const image = join(fixture.env.RSRS_DATA_DIR, 'snapshots', snapshot.id + '.db');
    assert.equal(hash(await readFile(image)), snapshot.database_sha256);
    assert.deepEqual(await readFile(path), await readFile(image));
    assert.deepEqual(goldenSnapshot(fixture.path), committed, 'Snapshot and detached recovery must preserve the active source');
    const recovered = goldenSnapshot(path);
    assert.deepEqual(recovered.schema, committed.schema, 'Detached copy must preserve every schema object');
    assert.deepEqual(Object.keys(recovered.tables), Object.keys(committed.tables));
    for (const [name, table] of Object.entries(committed.tables)) {
      const expected = {...table};
      // Portable recovery deliberately removes access credentials and the original active-path receipt.
      if (name === 'access_grants') expected.rows = [];
      if (name === 'meta') expected.rows = expected.rows.filter(row => row.key !== 'preview.store.scope.v1');
      assert.deepEqual(recovered.tables[name], expected, 'Full detached table parity: ' + name);
    }
    const queue = committed.tables.sync_outbox.rows;
    const createdPayload = {kind: payload.category, tags: payload.tags.join(','), title: payload.title,
      content: payload.content, user: 'fixture', computer: device, project: payload.project,
      created_at: created.created_at, updated_at: created.updated_at, emotion: -1, parent_id: '',
      importance: payload.importance, device, modified_by: device};
    const editedPayload = {...createdPayload, title: 'Edited fixture', content: 'offline edited\n' + 'body '.repeat(256),
      updated_at: edited.updated_at};
    const deletedPayload = {kind: 'knowledge', tags: '', title: 'Legacy fixture',
      content: 'Frozen synthetic historical format sample.', user: 'fixture', computer: '', project: '',
      created_at: fixture.row.updated_at, updated_at: fixture.row.updated_at, emotion: -1, parent_id: '',
      importance: 'normal', device: '', modified_by: ''};
    const expectations = {createdId: created.id, deletedId: fixture.row.id, createdPayload, editedPayload, deletedPayload,
      deletedClock: committed.tables.memories.rows.find(row => row.id === fixture.row.id).updated_at,
      deleteStarted, deleteFinished};
    await writeFile(join(fixture.root, 'full-manifests.json'), JSON.stringify({legacy: original.before,
      convertedQueue, expectedCaptures: expectations, committed, detached: recovered}, null, 2) + '\n');
    assertPendingCaptures(queue, convertedQueue, expectations);
    await run.stop();
    run = await start(binary, fixture, receipt);
    assert.equal(run.health.readiness.local, 'ready');
    assert.deepEqual((await call(run.base, fixture.token, '/v1/memories/' + edited.id)).data, editedRecord);
    assert.equal((await call(run.base, fixture.token, '/v1/memories/' + fixture.row.id)).status, 404);
    await run.stop();
    assert.deepEqual(goldenSnapshot(fixture.path), committed, 'Keyless restart must preserve full committed generation');
    assert.deepEqual(goldenSnapshot(original.backup), original.before, 'Upgraded edits must preserve legacy generation');
    const legacyCopy = join(fixture.root, 'separate-legacy-copy.db');
    await copyFile(original.backup, legacyCopy);
    assert.deepEqual(goldenSnapshot(legacyCopy), original.before);
    receipt.recovery = {result: 'PASS', snapshot, detached: path, legacyPreservedCopy: legacyCopy,
      pending: queue.map(row => ({opId: row.op_id, parent: row.parent_op_id, state: row.state,
        deleted: row.deleted, payloadSha256: hash(JSON.stringify(row))})),
      committedManifestSha256: hash(JSON.stringify(committed)), restoredManifestSha256: hash(JSON.stringify(recovered))};
  } finally {
    if (run.runtime.child.exitCode === null && run.runtime.child.signalCode === null) await run.stop();
  }
}

async function unsupported(binary, receipt, retain) {
  await withGoldenFixture(binary, async fixture => {
    assert.notEqual(Number(fixture.env.RSRS_RPC_PORT), 18363);
    const db = new DatabaseSync(fixture.path);
    try { db.exec('ALTER TABLE memories ADD COLUMN unsupported_recovery_field TEXT'); }
    finally { db.close(); }
    const before = goldenSnapshot(fixture.path);
    const source = await readFile(fixture.path);
    const session = await readFile(join(fixture.env.RSRS_DATA_DIR, 'session.json'));
    const process = ownedProcess(binary, ['serve', '--foreground', '--host', '127.0.0.1',
      '--port', fixture.env.RSRS_RPC_PORT, '--data-dir', fixture.env.RSRS_DATA_DIR],
    {cwd: fixture.root, env: fixture.env, stdio: ['ignore', 'pipe', 'pipe']});
    const diagnostic = startupDiagnostics(process.child);
    try {
      const result = await waitFor(() => process.child.exitCode !== null ? process.closed : undefined,
        'unsupported-field deliberate startup refusal');
      assert.equal(result.code, 2, diagnostic());
      assert.equal(result.signal, null);
      assert.deepEqual(goldenSnapshot(fixture.path), before);
      assert.deepEqual(await readFile(fixture.path), source);
      assert.deepEqual(await readFile(join(fixture.env.RSRS_DATA_DIR, 'session.json')), session);
      assert.deepEqual(await listBackups(fixture.path), []);
      receipt.unsupportedField = {result: 'HOLD', pid: process.child.pid, exitCode: result.code, fixture: fixture.root,
        sourceManifestSha256: hash(JSON.stringify(before)), sourceSha256: hash(source)};
      await writeFile(join(fixture.root, 'hold-manifest.json'), JSON.stringify(before, null, 2) + '\n');
    } finally {
      await process.stop();
      receipt.processes.push({pid: process.child.pid, port: Number(fixture.env.RSRS_RPC_PORT),
        profile: fixture.env.RSRS_DATA_DIR, stopOwner: 'preview-recovery-process.mjs', stop: 'STOP_AND_JOIN',
        code: process.child.exitCode, signal: process.child.signalCode, stopped: new Date().toISOString()});
    }
  }, 'rsrs.db', {retain});
}

export async function verifyPreviewRecovery(binary, cli, options = {}) {
  await assertBinary(binary, 'Runtime');
  await assertBinary(cli, 'CLI');
  const began = performance.now();
  const receipt = {result: 'INCOMPLETE', platform: process.platform, arch: process.arch,
    source: options.source ?? 'UNVERIFIED', runtime: {path: binary, sha256: hash(await readFile(binary))},
    cli: {path: cli, sha256: hash(await readFile(cli))}, identity: options.identity ?? 'native-development',
    stopOwner: 'preview-recovery-process.mjs', processes: [], started: new Date().toISOString(),
    harnessSha256: hash(await readFile(fileURLToPath(import.meta.url)))};
  try {
    const failures = [];
    try {
      await withGoldenFixture(binary, async fixture => {
        receipt.fixture = fixture.root;
        const original = await interrupt(binary, fixture, receipt);
        await preserve(binary, cli, fixture, original, receipt);
      }, 'rsrs.db', {retain: Boolean(options.receipt), bound: true});
    } catch (error) {
      receipt.interruptedRecovery = {result: 'FAIL', error: error.message};
      failures.push(error);
    }
    if (failures.length) {
      try {
        await withGoldenFixture(binary, async fixture => {
          receipt.independentFixture = fixture.root;
          await preserve(binary, cli, fixture, undefined, receipt);
        }, 'rsrs.db', {retain: Boolean(options.receipt), bound: true});
      } catch (error) {
        receipt.independentRecovery = {result: 'FAIL', error: error.message};
        failures.push(error);
      }
    }
    try { await unsupported(binary, receipt, Boolean(options.receipt)); }
    catch (error) { receipt.unsupportedField = {result: 'FAIL', error: error.message}; failures.push(error); }
    if (failures.length) {
      receipt.result = 'FAIL';
      throw new AggregateError(failures, failures.map(error => error.message).join('\n'));
    }
    receipt.result = 'PASS';
    return receipt;
  } finally {
    receipt.elapsedMs = performance.now() - began;
    if (options.receipt) {
      const manifests = {};
      for (const [name, root, file] of [
        ['interruption', receipt.fixture, 'interruption-manifest.json'],
        ['recovered', receipt.independentFixture ?? receipt.fixture, 'full-manifests.json'],
        ['interruptedRecovered', receipt.independentFixture ? receipt.fixture : undefined, 'full-manifests.json'],
        ['unsupported', receipt.unsupportedField?.fixture, 'hold-manifest.json'],
      ]) {
        if (!root) continue;
        try { manifests[name] = JSON.parse(await readFile(join(root, file), 'utf8')); }
        catch (error) { if (error.code !== 'ENOENT') throw error; }
      }
      const bytes = JSON.stringify(manifests, null, 2) + '\n';
      receipt.manifestsSha256 = hash(bytes);
      await writeFile(options.receipt + '.manifests.json', bytes);
      await writeFile(options.receipt, JSON.stringify(receipt, null, 2) + '\n');
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [binary, cli, receipt, source] = process.argv.slice(2);
  await verifyPreviewRecovery(resolve(binary), resolve(cli), {receipt: resolve(receipt), source});
  console.log('PASS COMPILED PREVIEW PROCESS RECOVERY');
}
