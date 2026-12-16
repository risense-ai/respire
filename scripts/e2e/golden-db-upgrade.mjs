import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readdir, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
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

async function startAndVerify(binary, root, env, synthetic, token) {
  const port = Number(env.RSRS_RPC_PORT);
  const base = `http://127.0.0.1:${port}`;
  const runtime = ownedProcess(
    binary,
    ['serve', '--host', '127.0.0.1', '--port', String(port), '--data-dir', env.RSRS_DATA_DIR],
    {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']},
  );
  const diagnostics = startupDiagnostics(runtime.child);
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

export async function verifyGoldenDbUpgrade(runtimeBinary) {
  await assertBinary(runtimeBinary, 'Runtime');
  const root = await mkdtemp(join(tmpdir(), 'respire-golden-db-'));
  await withCleanup(async () => {
    const token = `e2e-${randomUUID()}`;
    const port1 = await loopbackPort();
    const env = isolatedEnv(root, port1, token);
    await mkdir(env.RSRS_DATA_DIR);
    const synthetic = await prepareModernReady(root, env, token, {deviceLocal: true});
    await copyFile(GOLDEN_DB, join(env.RSRS_DATA_DIR, 'rsrs.db'));

    let created;
    const run1 = await startAndVerify(runtimeBinary, root, env, synthetic, token);
    try {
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
    const backupsAfterUpgrade = await listBackups(env.RSRS_DATA_DIR);
    assert.ok(backupsAfterUpgrade.length >= 1, 'Expected pre-DDL upgrade backup file in data dir');

    const port2 = await loopbackPort();
    const env2 = {...env, RSRS_RPC_PORT: String(port2)};
    const run2 = await startAndVerify(runtimeBinary, root, env2, synthetic, token);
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
    const backupsAfterRestart = await listBackups(env.RSRS_DATA_DIR);
    assert.deepEqual(
      backupsAfterRestart.sort(),
      backupsAfterUpgrade.sort(),
      'Clean restart must not create duplicate upgrade backups',
    );
  }, async () => {
    await rm(root, {
      recursive: true,
      force: true,
      maxRetries: process.platform === 'win32' ? 3 : 0,
      retryDelay: 100,
    });
  });
}
