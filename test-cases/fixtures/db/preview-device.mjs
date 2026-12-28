// Upgrade a real #359 profile in place. Only this harness owns the profile and processes.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {appendFileSync} from 'node:fs';
import {mkdir, mkdtemp, readFile, readdir, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {assertBinary, httpTarget, isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../targets.mjs';
import {prepareModernReady, unlockBody, unlockModernReady} from '../../modern-ready.mjs';
import {checkPrivacyBinding, checkPrivacyBackup, checkPrivacySql, exportPrivacySource, seedPrivacySource, sha256} from './preview-privacy-source.mjs';
import {enablePrivacyMetadata} from './preview-privacy-enable.mjs';
import {goldenSnapshot} from '../../../scripts/e2e/golden-db-upgrade.mjs';
import {verifyLegacyCold} from './rich-cold-407.mjs';

async function historicalDevice(old, preview, syncAccount, marker, runProfile, capture, privacy) {
  await assertBinary(preview, 'Preview');
  const root = await mkdtemp(join(tmpdir(), 'respire-upgrade-'));
  const token = randomUUID();
  const headers = {authorization: 'Bearer ' + token};
  const env = isolatedEnv(root, await loopbackPort(), token);
  const profile = env.RSRS_DATA_DIR;
  const endpoint = join(profile, 'runtime', 'endpoint.json');
  let runtime;
  async function start(binary) {
    const port = await loopbackPort();
    assert.notEqual(port, 15169);
    assert.notEqual(port, 18363);
    env.RSRS_RPC_PORT = String(port);
    const base = 'http://127.0.0.1:' + port;
    runtime = ownedProcess(binary, ['serve', '--foreground', '--host', '127.0.0.1', '--port', String(port), '--data-dir', profile],
      {cwd: root, env, stdio: capture ? ['ignore', 'pipe', 'pipe'] : 'ignore'});
    if (capture) {
      for (const stream of [runtime.child.stdout, runtime.child.stderr]) {
        stream.on('data', chunk => appendFileSync(join(capture, 'logs', 'runtime.log'), chunk));
      }
    }
    const target = httpTarget(base, headers);
    const deadline = Date.now() + 30000;
    while (Date.now() < deadline) {
      await delay(80);
      runtime.assertRunning();
      let owner;
      try { owner = JSON.parse(await readFile(endpoint, 'utf8')); }
      catch (err) { if (err.code === 'ENOENT') continue; throw err; }
      if (owner.pid !== runtime.child.pid) continue;
      assert.equal(owner.url, base);
      const {data} = await target.request({method:'GET', path:'/v1/health'});
      if (data.status === 'starting') continue;
      assert.equal(data.pid, owner.pid);
      assert.equal(data.instance_id, owner.instance_id);
      return {base, target, health:data};
    }
    assert.fail('No owned Runtime endpoint');
  }

  return withCleanup(async () => {
    await mkdir(profile);
    const fixture = await prepareModernReady(root, env, token, {syncAccount});
    const first = await start(old);
    await unlockModernReady(first.base, runtime.child.pid, profile, fixture, token, () => runtime.assertRunning());
    const body = {title:'pending', content:'x'.repeat(501) + marker, importance:'trivial'};
    let path;
    if (!privacy?.receiverOnly) {
      const saved = await first.target.request({method:'POST', path:'/v1/memories', body});
      assert.equal(saved.status, 201);
      path = '/v1/memories/' + saved.data.id;
    }
    await runtime.stop();
    let enabled;
    if (privacy) {
      const owner = JSON.parse(await readFile(endpoint, 'utf8'));
      assert.equal(owner.pid, runtime.child.pid, 'Remove only the joined owned endpoint');
      await rm(endpoint);
      privacy.participants?.push(profile);
      enabled = await enablePrivacyMetadata(privacy.cli, old, env, fixture, privacy.mode,
        {historical_sha256: sha256(await readFile(old)), preview_sha256: sha256(await readFile(preview)),
          profiles: privacy.participants ?? [profile], planned_profiles: privacy.participants ? 2 : 1});
    }
    const source = privacy && !privacy.receiverOnly ? await (privacy.seed ?? seedPrivacySource)(join(profile, 'rsrs.db'), syncAccount, privacy.markers,
      {includeUnknown: privacy.kind === 'unknown', gateMode: enabled.mode}) : undefined;
    if (source) {
      source.receipt.enable = enabled;
      checkPrivacySql(join(profile, 'rsrs.db'), source, false);
      await exportPrivacySource(join(capture ?? root, 'privacy-source-' + source.receipt.id + '.json'), source);
    }
    return runProfile({profile, fixture, source, env, enabled, start, stop: () => runtime.stop(),
      pid: () => runtime.child.pid, running: () => runtime.assertRunning(), token, headers, path, body});
  }, async () => {
    await runtime?.stop();
    await rm(root, {recursive:true, force:true, maxRetries:3});
  });
}

// Empty old receiver: the same joined maintenance path, without producer writes or seeds.
export async function metadataReceiver(old, preview, syncAccount, cli, participants, capture, run) {
  return historicalDevice(old, preview, syncAccount, '',
    async ({profile, fixture, env, enabled, start, pid, running, token}) => {
      const ready = await start(old);
      await unlockModernReady(ready.base, pid(), profile, fixture, token, running);
      return run({target: ready.target, env, enabled});
    }, capture, {receiverOnly: true, cli, mode: 'controlled_writers', participants});
}

export async function migratedDevice(old, preview, syncAccount, marker, run, capture, privacy) {
  return historicalDevice(old, preview, syncAccount, marker,
    async ({profile, fixture, source, start, stop, pid, token, headers, path, body}) => {
    const {base, target, health} = await start(preview);
    assert.equal(health.readiness.local, 'locked');
    assert(health.capabilities.includes('library.migrate.v1'));
    const {instance_id, generation, data_dir} = health;
    const migrate = () => target.request({method:'POST', path:'/v1/library/migrate', body:{instance_id, generation, data_dir}});
    let unlockScope;
    async function unlock(material, status) {
      const current = await target.request({method:'GET', path:'/v1/health'});
      assert.equal(current.status, 200);
      assert.equal(current.data.instance_id, instance_id);
      assert.equal(current.data.pid, pid());
      unlockScope = {initial_generation: generation, generation: current.data.generation};
      const response = await fetch(base + '/api/runtime/unlock', {method:'POST', redirect:'error',
        headers:{...headers, 'content-type':'application/json'}, body:JSON.stringify(unlockBody(profile, current.data, material))});
      assert.equal(response.status, status);
      return response.json();
    }
    assert.equal((await migrate()).status, 409);
    await unlock({...fixture, superPassword:'invalid'}, 409);
    assert.equal((await unlock(fixture, 200)).store_ready, false);
    assert.equal((await migrate()).status, 200, 'Explicit conversion');
    assert.equal((await migrate()).status, 409);
    const check = async client => {
      const result = await client.request({method:'GET', path});
      assert.equal(result.status, 200);
      assert.equal(result.data.content, body.content);
    };
    await check(target);
    if (source) checkPrivacySql(join(profile, 'rsrs.db'), source);
    assert((await readdir(profile)).some(file => file.includes('.bak-pre-v')));
    if (source) {
      const backups = (await readdir(profile)).filter(file => file.includes('.bak-pre-v'));
      assert.equal(backups.length, 1);
      await checkPrivacyBackup(join(profile, backups[0]), source);
    }
    assert.equal((await unlock(fixture, 200)).store_ready, true, 'Fresh-scope successful re-unlock');
    if (source) {
      source.receipt.reunlock = {...unlockScope, status: 200, store_ready: true};
      const binding = await target.request({method:'GET', path:'/v1/sync/status'});
      assert.equal(binding.status, 200);
      assert.equal(binding.data.remote_configured, true);
      source.receipt.binding = {...checkPrivacyBinding(join(profile, 'rsrs.db'), syncAccount),
        remote_configured: true, reunlock: 'SUCCESS'};
    }
    await run(target, check, source);
    await stop();
    const committed = source ? goldenSnapshot(source.databasePath) : undefined;
    const restarted = await start(preview);
    assert.equal(restarted.health.readiness.local, 'ready');
    await check(restarted.target);
    if (source && !privacy.seed) checkPrivacySql(join(profile, 'rsrs.db'), source, true, {outgoing: !source.receipt.sync_completed});
    if (source) assert.deepEqual(goldenSnapshot(source.databasePath), committed, 'Keyless cold restart retains every committed typed cell');
    console.log(source ? 'PASS SYNTHETIC historical conversion, fresh-scope unlock and keyless cold SQL read; see coverage receipt'
      : 'PASS #359 pending conversion, refusal, retry, sync and keyless cold read');
    return source?.receipt;
  }, capture, privacy);
}

// Actual frozen writer with the same supported enable/seed/process ownership.
// A separate entry point keeps legacy behavior out of Preview conversion state.
export async function legacyDevice(old, preview, syncAccount, marker, run, capture, privacy) {
  return historicalDevice(old, preview, syncAccount, marker,
    async ({profile, fixture, source, start, stop, pid, running, token, path, body}) => {
      const ready = await start(old);
      await unlockModernReady(ready.base, pid(), profile, fixture, token, running);
      const check = async client => {
        const result = await client.request({method: 'GET', path});
        assert.equal(result.status, 200);
        assert.equal(result.data.content, body.content);
      };
      await check(ready.target);
      await run(ready.target, check, source, path.split('/').at(-1));
      await stop();
      const committed = goldenSnapshot(source.databasePath);
      const restarted = await start(old);
      await unlockModernReady(restarted.base, pid(), profile, fixture, token, running);
      await check(restarted.target);
      await stop();
      const cold = goldenSnapshot(source.databasePath);
      const changed = [...new Set([...Object.keys(committed.tables), ...Object.keys(cold.tables)])]
        .filter(name => sha256(JSON.stringify(committed.tables[name] ?? null)) !== sha256(JSON.stringify(cold.tables[name] ?? null)))
        .map(name => ({table: name, before_rows: committed.tables[name]?.rows.length, after_rows: cold.tables[name]?.rows.length,
          before_sha256: sha256(JSON.stringify(committed.tables[name] ?? null)),
          after_sha256: sha256(JSON.stringify(cold.tables[name] ?? null))}));
      if (changed.length) {
        const address = new URL(syncAccount.addr);
        assert.equal(address.protocol, 'http:');
        assert.equal(address.hostname, '127.0.0.1');
        const response = await fetch(new URL('/pull', address), {redirect: 'error', signal: AbortSignal.timeout(15000),
          headers: {authorization: 'Bearer ' + syncAccount.token}});
        assert.equal(response.status, 200);
        const server = (await response.json()).blobs;
        // Preserve the raw difference even if the independent safety oracle fails.
        const evidence = {original: source.receipt.id, changed,
          memories_unchanged: sha256(JSON.stringify(committed.tables.memories)) === sha256(JSON.stringify(cold.tables.memories))};
        if (capture) await writeFile(join(capture, 'legacy-cold-' + source.receipt.id + '.json'),
          JSON.stringify(evidence, null, 2) + '\n', {flag: 'wx'});
        source.receipt.cold_reclamation = verifyLegacyCold(committed, cold, server);
      } else assert.deepEqual(cold, committed, 'Frozen writer cold restart retains every typed cell');
      return source.receipt;
    }, capture, privacy);
}
