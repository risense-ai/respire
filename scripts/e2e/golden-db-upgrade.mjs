import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {createCipheriv, createHash, hkdfSync, randomBytes, randomUUID} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readFile, readdir, realpath, rm, stat, writeFile} from 'node:fs/promises';
import {DatabaseSync} from 'node:sqlite';
import {tmpdir} from 'node:os';
import {basename, dirname, join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import {prepareModernReady, unlockBody} from '../../test-cases/modern-ready.mjs';
import {
  assertBinary,
  isolatedEnv,
  loopbackPort,
  ownedProcess,
  probeReadiness,
  startupDiagnostics,
  withCleanup,
} from '../../test-cases/targets.mjs';

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const FIXTURES = join(REPO_ROOT, 'test-cases', 'fixtures', 'db');
const GOLDEN_DB = join(FIXTURES, 'respire-1x-synthetic.db');
const GOLDEN_SHA = 'a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d';
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const quote = name => '"' + name.replaceAll('"', '""') + '"';

// Stock SQLite observes the original bytes independently of Runtime's mapper.
export function goldenSnapshot(path, {transaction = false} = {}) {
  const db = new DatabaseSync(path, {readOnly: true});
  try {
    // Opt-in live diagnostic snapshots pin all tables to one read generation.
    if (transaction) db.exec('BEGIN');
    assert.equal(db.prepare('PRAGMA quick_check').get().quick_check, 'ok');
    assert.deepEqual(db.prepare('PRAGMA foreign_key_check').all(), []);
    const schema = db.prepare('SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name').all();
    const tables = {};
    for (const {name} of schema.filter(row => row.type === 'table')) {
      const query = db.prepare(`SELECT * FROM ${quote(name)}`);
      query.setReadBigInts(true);
      tables[name] = {
        columns: db.prepare(`PRAGMA table_info(${quote(name)})`).all(),
        rows: query.all().map(row => Object.fromEntries(Object.entries(row).map(([key, value]) =>
          [key, typeof value === 'bigint' ? {integer: String(value)} :
            value instanceof Uint8Array ? {blob: Buffer.from(value).toString('hex')} : value])))
          .sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b))),
      };
    }
    return {version: db.prepare('PRAGMA user_version').get().user_version, schema, tables};
  } finally {
    db.close();
  }
}

export async function seedGolden(path) {
  assert.equal(hash(await readFile(GOLDEN_DB)), GOLDEN_SHA, 'Frozen Golden digest');
  await copyFile(GOLDEN_DB, path);
  const rowBytes = await readFile(join(FIXTURES, 'legacy-encrypted-row.json'));
  assert.equal(hash(rowBytes), '9ff3d60ba6b9ce2649364cc0d87e83ab1bea504b25cb233da1f1df27667ca5c9',
    'Frozen synthetic encrypted row digest');
  const row = JSON.parse(rowBytes);
  const db = new DatabaseSync(path);
  try {
    // These are the released trigger functions, using the same framing as seed_comprehensive.py.
    const witness = (domain, args) => hash(Buffer.concat([
      Buffer.from(`rsrs:witness:${domain}:v1\0`), Buffer.from(JSON.stringify(args)),
    ]));
    db.function('rsrs_witness_source_v1', {varargs: true}, (...args) => witness('source', args));
    db.function('rsrs_witness_event_v1', {varargs: true}, (...args) => witness('event', [1, ...args]));
    db.prepare(`INSERT INTO memories(id,user,ciphertext,nonce,embedding_enc,created_at,updated_at,dirty,kind,title)
      VALUES(?,?,?,?,?,?,?,1,'knowledge','Legacy fixture')`).run(row.id, row.user, row.ciphertext, row.nonce, row.embedding_enc,
      row.updated_at, row.updated_at);
    db.prepare(`INSERT INTO review_history(entry_id,record_revision,action,actor,happened_at,next_review_at,reason)
      VALUES(?,?,'reschedule',?,?,?,'synthetic review')`).run(row.id, 'sha256:' + 'a'.repeat(64),
      '{"kind":"owner_client","id":"fixture"}', row.updated_at, '2026-12-01T00:00:00.000Z');
    db.prepare('INSERT INTO access_grants(id,label,root_id,token_hash,created_at) VALUES(?,?,?,?,?)')
      .run('synthetic-grant', 'fixture', row.id, hash('public-test-only'), row.updated_at);
    db.prepare(`INSERT INTO query_log(ts_unix,ts,query,project,scope,candidates,candidate_scores,request_id)
      VALUES(?,?,?,?,?,?,?,?)`).run(1767225600, row.updated_at, 'fixture query', 'fixture', 'fixture',
      JSON.stringify([row.id]), '[0.75]', 'fixture-request');
    db.prepare('INSERT INTO skill_runs(skill_id,status,note,ts_unix) VALUES(?,?,?,?)')
      .run('fixture-skill', 'success', 'synthetic execution record', 1767225600);
  } finally {
    db.close();
  }
  return row;
}

async function goldenSession(profile, fixture) {
  const path = join(profile, 'session.json');
  const session = JSON.parse(await readFile(path, 'utf8'));
  // The pinned encrypted compatibility row uses this public synthetic URK.
  const kek = hkdfSync('sha256', Buffer.from(fixture.superPassword.slice(3), 'hex'),
    Buffer.from(session.kdf_salt, 'hex'), Buffer.from('onememory:kek:v4'), 32);
  const nonce = randomBytes(12);
  const cipher = createCipheriv('aes-256-gcm', kek, nonce);
  session.wrapped_urk = Buffer.concat([cipher.update(Buffer.alloc(32, 42)), cipher.final(), cipher.getAuthTag()]).toString('hex');
  session.urk_nonce = nonce.toString('hex');
  session.user = 'fixture';
  const bytes = Buffer.from(JSON.stringify(session));
  await writeFile(path, bytes, {mode: 0o600});
  return {...fixture, sessionSha256: hash(bytes)};
}

export function assertConverted(path, original, pendingState = 'device_pending') {
  const current = goldenSnapshot(path);
  assert.equal(current.version, 2, 'Explicit migration must publish Preview schema 2');
  for (const [name, table] of Object.entries(original.tables)) {
    assert(current.tables[name], `Retain original table ${name}`);
    const columns = current.tables[name].columns;
    for (const column of table.columns) {
      assert(columns.some(candidate => candidate.name === column.name && candidate.type === column.type),
        `Retain original column ${name}.${column.name}`);
    }
    // New metadata/sequence rows are additive; existing values remain authoritative.
    if (['meta', 'sqlite_sequence'].includes(name)) {
      for (const row of table.rows) {
        assert(current.tables[name].rows.some(candidate => JSON.stringify(candidate) === JSON.stringify(row)),
          `Retain original ${name} row`);
      }
      continue;
    }
    const names = table.columns.map(column => column.name)
      .filter(column => !(name === 'memories' && column === 'content_head') &&
        !(name === 'sync_outbox' && column === 'state'));
    const project = rows => rows.map(row => Object.fromEntries(names.map(column => [column, row[column]])))
      .sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
    assert.deepEqual(project(current.tables[name].rows), project(table.rows), `Preserve original ${name} authority`);
  }
  for (const row of current.tables.sync_outbox.rows) {
    assert.equal(row.state, pendingState, 'Converted history must retain its admitted delivery state');
  }
}

async function assertPrivateCustody(paths, env) {
  for (const path of paths) {
    if (process.platform === 'win32') {
      const script = [
        "$ErrorActionPreference = 'Stop'",
        '$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value',
        '$acl = Get-Acl -LiteralPath $env:RESPIRE_GOLDEN_CUSTODY_PATH',
        'if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $owner) { throw "Custody owner mismatch" }',
        'if (-not $acl.AreAccessRulesProtected) { throw "Private backup inherits access rules" }',
        'foreach ($rule in $acl.Access) { if ($rule.AccessControlType -eq "Allow" -and $rule.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value -ne $owner) { throw "Custody grants another identity" } }',
      ].join('; ');
      await promisify(execFile)(join(env.SystemRoot ?? env.WINDIR, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe'),
        ['-NoProfile', '-NonInteractive', '-Command', script],
        {env: {...env, RESPIRE_GOLDEN_CUSTODY_PATH: path}, windowsHide: true, timeout: 30_000});
    } else {
      assert.equal((await stat(path)).mode & 0o077, 0, 'Private custody must exclude group/other access');
    }
  }
}

export async function call(base, token, path, body) {
  const response = await fetch(base + path, {
    method: body === undefined ? 'GET' : 'POST', redirect: 'error', signal: AbortSignal.timeout(30_000),
    headers: {authorization: `Bearer ${token}`, 'content-type': 'application/json', connection: 'close'},
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return {status: response.status, data: await response.json()};
}

async function explicitMigration(base, runtime, env, synthetic, token, path) {
  const profile = env.RSRS_DATA_DIR;
  const deadline = Date.now() + 30_000;
  let endpoint, health;
  while (!health) {
    runtime.assertRunning();
    assert(Date.now() < deadline, 'Timed out waiting for deferred Golden Runtime');
    try {
      endpoint = JSON.parse(await readFile(join(profile, 'runtime', 'endpoint.json'), 'utf8'));
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
      await delay(50);
      continue;
    }
    assert.equal(endpoint.pid, runtime.child.pid);
    assert.equal(endpoint.url, base);
    const result = await call(base, token, '/v1/health');
    assert.equal(result.status, 200);
    if (result.data.status === 'starting') { await delay(50); continue; }
    health = result.data;
  }
  assert.equal(health.instance_id, endpoint.instance_id);
  assert.equal(health.pid, runtime.child.pid);
  assert.equal(await realpath(health.data_dir), await realpath(profile));
  assert.equal(health.readiness.local, 'locked');
  assert.equal(health.store_ready, false);
  assert(health.capabilities.includes('library.migrate.v1'));
  await assertDatabaseSelection(path);
  const before = goldenSnapshot(path);
  const bytes = await readFile(path);
  const session = await readFile(join(profile, 'session.json'));
  const destination = {instance_id: health.instance_id, generation: health.generation, data_dir: health.data_dir};
  const migrate = body => call(base, token, '/v1/library/migrate', body ?? destination);
  async function unchanged() {
    assert.deepEqual(goldenSnapshot(path), before, 'Deferred/refused migration changed source');
    assert.deepEqual(await readFile(path), bytes, 'Deferred/refused migration changed database bytes');
    assert.deepEqual(await readFile(join(profile, 'session.json')), session, 'Original credential custody changed');
    assert.deepEqual(await listBackups(path), [], 'Refusal must not publish a backup');
    await assertDatabaseSelection(path);
  }
  assert.equal((await migrate()).status, 409, 'Migration requires explicit factors');
  await unchanged();
  const unlock = material => call(base, token, '/api/runtime/unlock', unlockBody(profile, health, material));
  assert.equal((await unlock({...synthetic, superPassword: 'A3-' + '00'.repeat(18)})).status, 409,
    'A well-formed wrong key must fail authentication');
  await unchanged();
  const unlocked = await unlock(synthetic);
  assert.equal(unlocked.status, 200);
  assert.equal(unlocked.data.store_ready, false, 'Unlock alone must not convert legacy storage');
  await unchanged();
  for (const body of [{...destination, instance_id: randomUUID()}, {...destination, generation: destination.generation + 1},
    {...destination, data_dir: join(profile, 'wrong-destination')}]) {
    assert.equal((await migrate(body)).status, 409, 'Stale or wrong destination must be refused');
    await unchanged();
  }
  const migrated = await migrate();
  assert.equal(migrated.status, 200, `Explicit Golden conversion: ${JSON.stringify(migrated.data)}`);
  assert.equal(migrated.data.local, 'ready');
  assert.equal((await migrate()).status, 409, 'Repeated migration must be refused');
  await assertDatabaseSelection(path);
  const backups = await listBackups(path);
  assert.equal(backups.length, 1, 'Exactly one pre-DDL backup');
  assert.deepEqual(goldenSnapshot(join(profile, backups[0])), before, 'Full pre-DDL backup parity');
  assertConverted(path, before);
  assert.deepEqual(await readFile(join(profile, 'session.json')), session, 'Retain original wrapped credential custody');
  await assertPrivateCustody([join(profile, backups[0])], env);
  console.log('Golden: deferred unlock, missing/wrong factors, stale/wrong destination refusals, explicit migration, full backup parity');
  return health.instance_id;
}

async function startAndVerify(binary, root, env, synthetic, token, path) {
  const port = Number(env.RSRS_RPC_PORT);
  const base = `http://127.0.0.1:${port}`;
  const runtime = ownedProcess(
    binary,
    ['serve', '--host', '127.0.0.1', '--port', String(port), '--data-dir', env.RSRS_DATA_DIR],
    {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']},
  );
  const diagnostics = startupDiagnostics(runtime.child);
  try {
    const unlockedInstance = synthetic ? await explicitMigration(base, runtime, env, synthetic, token, path) : undefined;
    const deadline = Date.now() + 30_000;
    let health;
    while (!health) {
      runtime.assertRunning();
      assert(Date.now() < deadline, 'Timed out waiting for Golden DB Runtime health');
      try {
        health = await probeReadiness(base, runtime.child.pid, false, env.RSRS_DATA_DIR);
      } catch (err) {
        if (err.cause?.code !== 'ECONNREFUSED') throw err;
      }
      if (!health) await delay(50);
    }
    if (synthetic) assert.equal(health.instance_id, unlockedInstance);

    const statusRes = await fetch(`${base}/v1/status/light`, {
      redirect: 'error',
      signal: AbortSignal.timeout(10_000),
      headers: {authorization: `Bearer ${token}`, accept: 'application/json', connection: 'close'},
    });
    assert.equal(statusRes.status, 200, 'Expected GET /v1/status/light 200 on upgraded Golden DB');
    const statusDoc = await statusRes.json();
    assert.ok(
      typeof statusDoc?.local_total === 'number' && statusDoc.local_total >= 1,
      'Expected seeded memory preserved in upgraded respire-1x-synthetic.db',
    );
    return {pid: runtime.child.pid, localTotal: statusDoc.local_total, runtime, base};
  } catch (err) {
    await Promise.race([runtime.closed, delay(250)]);
    await runtime.stop().catch(() => {});
    throw new Error(`Golden DB startup failed (${diagnostics()}): ${err.message}`, {cause: err});
  }
}

export async function listBackups(path) {
  const entries = await readdir(dirname(path));
  return entries.filter(name => name.startsWith(basename(path) + '.bak-pre-'));
}

async function assertDatabaseSelection(path) {
  assert((await stat(path)).isFile(), 'Selected source must remain at its original path');
  const other = basename(path) === 'rsrs.db' ? 'onememory.db' : 'rsrs.db';
  assert.deepEqual((await readdir(dirname(path))).filter(name => name.startsWith(other)), [],
    'Must not create an alternate database, sidecar or backup');
}

export async function withGoldenFixture(runtimeBinary, run, databaseName = 'rsrs.db', {retain = false, bound = false} = {}) {
  assert(['rsrs.db', 'onememory.db'].includes(databaseName), 'Expected a supported database filename');
  await assertBinary(runtimeBinary, 'Runtime');
  const root = await mkdtemp(join(tmpdir(), 'respire-golden-db-'));
  await withCleanup(async () => {
    const token = `e2e-${randomUUID()}`;
    const port1 = await loopbackPort();
    const env = isolatedEnv(root, port1, token);
    await mkdir(env.RSRS_DATA_DIR);
    const fixture = await prepareModernReady(root, env, token, {deviceLocal: !bound});
    const synthetic = await goldenSession(env.RSRS_DATA_DIR, fixture);
    const path = join(env.RSRS_DATA_DIR, databaseName);
    const row = await seedGolden(path);
    await assertDatabaseSelection(path);
    await run({root, token, port1, env, synthetic, row, path});
    await assertDatabaseSelection(path);
  }, async () => {
    if (!retain) await rm(root, {recursive: true, force: true, maxRetries: process.platform === 'win32' ? 3 : 0, retryDelay: 100});
  });
  assert.equal(hash(await readFile(GOLDEN_DB)), GOLDEN_SHA, 'Run must leave tracked Golden untouched');
}

export async function verifyGoldenDbRefusal(runtimeBinary, schema) {
  assert(['unknown', 'newer'].includes(schema), 'Expected a named schema refusal control');
  await withGoldenFixture(runtimeBinary, async ({root, env, path}) => {
    const sessionPath = join(env.RSRS_DATA_DIR, 'session.json');
    const db = new DatabaseSync(path);
    try {
      db.exec(schema === 'unknown' ? 'CREATE TABLE unidentified_authority(value TEXT)' : 'PRAGMA user_version=999001');
    } finally {
      db.close();
    }
    const before = goldenSnapshot(path);
    const bytes = await readFile(path);
    const session = await readFile(sessionPath);
    const runtime = ownedProcess(runtimeBinary,
      ['serve', '--foreground', '--host', '127.0.0.1', '--port', env.RSRS_RPC_PORT, '--data-dir', env.RSRS_DATA_DIR],
      {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']});
    let diagnostic = '';
    runtime.child.stderr.on('data', chunk => { diagnostic += chunk.toString(); });
    const timer = new AbortController();
    try {
      const result = await Promise.race([runtime.closed, delay(30_000, undefined, {signal: timer.signal}).then(() => {
        throw new Error('Unknown/newer schema was not refused at startup');
      })]);
      assert.equal(result.signal, null, 'Schema refusal must be a deliberate process exit');
      assert.equal(result.code, 2, 'Schema refusal must fail startup');
      assert.match(diagnostic, schema === 'unknown' ? /inconsistent library shape requires recovery/ :
        /Unsupported local memory database version 999001; this Runtime supports version 2/,
        'Startup must report a schema refusal');
      assert.deepEqual(goldenSnapshot(path), before, 'Schema refusal changed original logical state');
      assert.deepEqual(await readFile(path), bytes, 'Schema refusal changed original bytes');
      assert.deepEqual(await readFile(sessionPath), session, 'Schema refusal changed wrapped credential custody');
      assert.deepEqual(await listBackups(path), [], 'Schema refusal must precede backup/DDL');
      console.log(`Golden: ${schema} schema refused at startup; original bytes, schema, rows and custody retained`);
    } finally {
      timer.abort();
      await runtime.stop();
    }
  });
}

export async function verifyGoldenDbUpgrade(runtimeBinary, databaseName = 'rsrs.db') {
  await withGoldenFixture(runtimeBinary, async ({root, token, port1, env, synthetic, row, path}) => {
    let created;
    const run1 = await startAndVerify(runtimeBinary, root, env, synthetic, token, path);
    try {
      const seeded = await call(run1.base, token, `/v1/memories/${encodeURIComponent(row.id)}`);
      assert.equal(seeded.status, 200);
      assert.equal(seeded.data.content, 'Frozen synthetic historical format sample.');
      const createdRes = await fetch(`${run1.base}/v1/memories`, {
        method: 'POST',
        redirect: 'error',
        signal: AbortSignal.timeout(10_000),
        headers: {
          authorization: `Bearer ${token}`,
          'content-type': 'application/json',
          accept: 'application/json',
          connection: 'close',
        },
        body: JSON.stringify({content: 'golden-db-post-upgrade-memory'}),
      });
      assert.equal(createdRes.status, 201, 'Expected POST /v1/memories 201 on upgraded Golden DB');
      created = await createdRes.json();
      assert.ok(typeof created?.id === 'string' && created.id.length > 0);
    } finally {
      await run1.runtime.stop();
    }
    await rm(join(env.RSRS_DATA_DIR, 'runtime', 'endpoint.json'), {force: true});
    await assertDatabaseSelection(path);
    const backupsAfterUpgrade = await listBackups(path);
    assert.ok(backupsAfterUpgrade.length >= 1, 'Expected pre-DDL upgrade backup file in data dir');
    const upgraded = goldenSnapshot(path);
    const backup = goldenSnapshot(join(env.RSRS_DATA_DIR, backupsAfterUpgrade[0]));

    const port2 = await loopbackPort();
    const env2 = {...env, RSRS_RPC_PORT: String(port2)};
    assert.notEqual(port2, 15169);
    assert.notEqual(port2, port1);
    const run2 = await startAndVerify(runtimeBinary, root, env2, undefined, token, path);
    try {
      const readRes = await fetch(`${run2.base}/v1/memories/${encodeURIComponent(created.id)}`, {
        redirect: 'error',
        signal: AbortSignal.timeout(10_000),
        headers: {authorization: `Bearer ${token}`, accept: 'application/json', connection: 'close'},
      });
      assert.equal(readRes.status, 200, 'Expected post-upgrade memory persisted across restart');
      const readBack = await readRes.json();
      assert.equal(readBack?.content, 'golden-db-post-upgrade-memory');
    } finally {
      await run2.runtime.stop();
    }
    assert.notEqual(run2.pid, run1.pid, 'Restart must spawn a distinct Runtime process');
    assert.ok(run2.localTotal >= run1.localTotal + 1, 'Memory count must include post-upgrade write');
    const backupsAfterRestart = await listBackups(path);
    assert.deepEqual(
      backupsAfterRestart.sort(),
      backupsAfterUpgrade.sort(),
      'Clean restart must not create duplicate upgrade backups',
    );
    assert.deepEqual(goldenSnapshot(path), upgraded,
      'Clean keyless restart must preserve the full committed state');
    assert.deepEqual(goldenSnapshot(join(env.RSRS_DATA_DIR, backupsAfterUpgrade[0])), backup,
      'Post-upgrade writes and restart must preserve the original rollback generation');
    console.log(`Golden ${databaseName}: seeded full read, post-upgrade write, keyless cold restart, exact committed state and backup idempotence`);
  }, databaseName);
}
