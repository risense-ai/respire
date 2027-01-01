import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readdir, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {prepareModernReady, unlockModernReady} from '../../test-cases/modern-ready.mjs';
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
const GOLDEN_DB = join(REPO_ROOT, 'test-cases', 'fixtures', 'db', 'comprehensive-synthetic.db');

const SEED_ID = '00000000-0000-4000-8000-000000000001';
const SEED_TEXT = 'Frozen synthetic historical format sample.';

function launchRuntime(binary, root, env) {
  const port = Number(env.RSRS_RPC_PORT);
  const base = `http://127.0.0.1:${port}`;
  const runtime = ownedProcess(
    binary,
    ['serve', '--host', '127.0.0.1', '--port', String(port), '--data-dir', env.RSRS_DATA_DIR],
    {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']},
  );
  return {runtime, base, diagnostics: startupDiagnostics(runtime.child)};
}

async function startAndVerify(binary, root, env, synthetic, token) {
  const {runtime, base, diagnostics} = launchRuntime(binary, root, env);
  try {
    const unlockedInstance = await unlockModernReady(
      base,
      runtime.child.pid,
      env.RSRS_DATA_DIR,
      synthetic,
      token,
      () => runtime.assertRunning(),
    );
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
    assert.equal(health.instance_id, unlockedInstance);

    const statusRes = await fetch(`${base}/v1/status/light`, {
      redirect: 'error',
      signal: AbortSignal.timeout(10_000),
      headers: {authorization: `Bearer ${token}`, accept: 'application/json', connection: 'close'},
    });
    assert.equal(statusRes.status, 200, 'Expected GET /v1/status/light 200 on upgraded Golden DB');
    const statusDoc = await statusRes.json();
    assert.ok(
      typeof statusDoc?.local_total === 'number' && statusDoc.local_total >= 1,
      'Expected seeded memory preserved in upgraded comprehensive-synthetic.db',
    );
    return {pid: runtime.child.pid, localTotal: statusDoc.local_total, runtime, base};
  } catch (err) {
    await Promise.race([runtime.closed, delay(250)]);
    await runtime.stop().catch(() => {});
    throw new Error(`Golden DB startup failed (${diagnostics()}): ${err.message}`, {cause: err});
  }
}

async function listBackups(dataDir) {
  const entries = await readdir(dataDir);
  return entries.filter(name => /^rsrs\.db\.bak-pre-/.test(name));
}

async function withGoldenDb(urk, verify) {
  const root = await mkdtemp(join(tmpdir(), 'respire-golden-db-'));
  await withCleanup(async () => {
    const token = `e2e-${randomUUID()}`;
    const port1 = await loopbackPort();
    const env = isolatedEnv(root, port1, token);
    await mkdir(env.RSRS_DATA_DIR);
    const synthetic = await prepareModernReady(root, env, token, {deviceLocal: true, urk});
    const path = join(env.RSRS_DATA_DIR, 'rsrs.db');
    await copyFile(GOLDEN_DB, path);
    await verify({root, env, synthetic, token, path});
  }, async () => {
    await rm(root, {
      recursive: true,
      force: true,
      maxRetries: process.platform === 'win32' ? 3 : 0,
      retryDelay: 100,
    });
  });
}

function inspectDatabase(path, version, verify) {
  const db = new DatabaseSync(path, {readOnly: true});
  try {
    assert.equal(db.prepare('PRAGMA user_version').get().user_version, version);
    verify(db);
  } finally {
    db.close();
  }
}

async function readMemory(base, token, id) {
  const response = await fetch(`${base}/v1/memories/${encodeURIComponent(id)}`, {
    redirect: 'error',
    signal: AbortSignal.timeout(10_000),
    headers: {authorization: `Bearer ${token}`, accept: 'application/json', connection: 'close'},
  });
  assert.equal(response.status, 200, `Expected GET /v1/memories/${id} to succeed`);
  return response.json();
}

export async function verifyGoldenDbUpgrade(runtimeBinary) {
  await assertBinary(runtimeBinary, 'Runtime');
  await withGoldenDb(Buffer.alloc(32, 99), async ({root, env, synthetic, token, path}) => {
    const {runtime, base} = launchRuntime(runtimeBinary, root, env);
    try {
      await assert.rejects(
        unlockModernReady(base, runtime.child.pid, env.RSRS_DATA_DIR, synthetic, token, () => runtime.assertRunning()),
        {message: /^(Synthetic setup HTTP request failed at \/api\/runtime\/unlock|Synthetic host unlock did not open the store)$/},
      );
    } finally {
      await runtime.stop();
    }
    inspectDatabase(path, 2, db => {
      const seed = db.prepare('SELECT length(ciphertext) AS size, source_token, content, deleted FROM memories WHERE id = ?').get(SEED_ID);
      assert.ok(seed?.size > 0, 'Wrong key must preserve the encrypted seed');
      assert.equal(seed.source_token, '', 'Wrong key must not stamp source_token');
      assert.equal(seed.content, '', 'Wrong key must not populate plaintext content');
      assert.equal(seed.deleted, 0);
    });
    const backupsOnWrongKey = await listBackups(env.RSRS_DATA_DIR);
    assert.ok(backupsOnWrongKey.length >= 1, 'Expected pre-DDL upgrade backup before schema expansion');
  });

  await withGoldenDb(Buffer.alloc(32, 42), async ({root, env, synthetic, token, path}) => {
    let created;
    const run1 = await startAndVerify(runtimeBinary, root, env, synthetic, token);
    try {
      const seed = await readMemory(run1.base, token, SEED_ID);
      assert.ok(seed.content.includes(SEED_TEXT), 'Expected decrypted seed content via HTTP');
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
    inspectDatabase(path, 2, db => {
      const memory = db.prepare('SELECT content, ciphertext, source_token, length(source_token) AS tokenSize FROM memories WHERE id = ?');
      const seed = memory.get(SEED_ID);
      assert.equal(seed?.ciphertext, '', 'Migrated seed must clear legacy ciphertext column');
      assert.equal(seed?.tokenSize, 35, 'Migrated seed must compact source_token to v2:<32hex>');
      assert.ok(seed.source_token.startsWith('v2:'), 'Migrated seed source_token must use v2: prefix');
      assert.ok(seed.content.includes(SEED_TEXT), 'Expected decrypted seed content in SQLite');
      const written = memory.get(created.id);
      assert.equal(written?.ciphertext, '');
      assert.ok(written.tokenSize > 0);
    });
    await rm(join(env.RSRS_DATA_DIR, 'runtime', 'endpoint.json'), {force: true});
    const backupsAfterUpgrade = await listBackups(env.RSRS_DATA_DIR);
    assert.ok(backupsAfterUpgrade.length >= 1, 'Expected pre-DDL upgrade backup file in data dir');

    const port2 = await loopbackPort();
    const env2 = {...env, RSRS_RPC_PORT: String(port2)};
    const run2 = await startAndVerify(runtimeBinary, root, env2, synthetic, token);
    try {
      const readBack = await readMemory(run2.base, token, created.id);
      assert.equal(readBack?.content, 'golden-db-post-upgrade-memory');
    } finally {
      await run2.runtime.stop();
    }
    assert.notEqual(run2.pid, run1.pid, 'Restart must spawn a distinct Runtime process');
    assert.ok(run2.localTotal >= run1.localTotal + 1, 'Memory count must include post-upgrade write');
    const backupsAfterRestart = await listBackups(env.RSRS_DATA_DIR);
    assert.deepEqual(
      backupsAfterRestart.sort(),
      backupsAfterUpgrade.sort(),
      'Clean restart must not create duplicate upgrade backups',
    );
  });
}
