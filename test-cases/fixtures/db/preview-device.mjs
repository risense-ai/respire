// Upgrade a real #359 profile in place. Only this harness owns the profile and processes.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {appendFileSync} from 'node:fs';
import {mkdir, mkdtemp, readFile, readdir, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {assertBinary, httpTarget, isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../targets.mjs';
import {prepareModernReady, unlockBody, unlockModernReady} from '../../modern-ready.mjs';
import {checkFullMetadataRefusal, checkPrivacyBackup, checkPrivacySql, exportPrivacySource, seedPrivacySource} from './preview-privacy-source.mjs';

export async function migratedDevice(old, preview, syncAccount, marker, run, capture, privacyFields) {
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
    const saved = await first.target.request({method:'POST', path:'/v1/memories', body});
    assert.equal(saved.status, 201);
    const path = '/v1/memories/' + saved.data.id;
    await runtime.stop();
    if (privacyFields) await checkFullMetadataRefusal(join(profile, 'rsrs.db'), syncAccount);
    const source = privacyFields ? await seedPrivacySource(join(profile, 'rsrs.db'), syncAccount, privacyFields) : undefined;
    if (source) {
      checkPrivacySql(join(profile, 'rsrs.db'), source, false);
      await exportPrivacySource(join(capture ?? root, 'privacy-source-' + source.receipt.id + '.json'), source);
    }
    const {base, target, health} = await start(preview);
    assert.equal(health.readiness.local, 'locked');
    assert(health.capabilities.includes('library.migrate.v1'));
    const {instance_id, generation, data_dir} = health;
    const migrate = () => target.request({method:'POST', path:'/v1/library/migrate', body:{instance_id, generation, data_dir}});
    async function unlock(material, status) {
      const response = await fetch(base + '/api/runtime/unlock', {method:'POST', redirect:'error',
        headers:{...headers, 'content-type':'application/json'}, body:JSON.stringify(unlockBody(profile, health, material))});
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
    if (!source) assert.equal((await unlock(fixture, 200)).store_ready, true);
    await run(target, check, source);
    if (source) {
      const refused = await unlock(fixture, 409);
      assert.equal(refused.error, 'runtime_unlock_failed');
      source.receipt.reunlock = {status: 409, error: refused.error};
    }
    await runtime.stop();
    const restarted = await start(preview);
    assert.equal(restarted.health.readiness.local, 'ready');
    await check(restarted.target);
    if (source) checkPrivacySql(join(profile, 'rsrs.db'), source);
    console.log(source ? 'PASS SYNTHETIC historical artifact conversion and keyless cold SQL read; extended sync UNTESTED'
      : 'PASS #359 pending conversion, refusal, retry, sync and keyless cold read');
    return source?.receipt;
  }, async () => {
    await runtime?.stop();
    await rm(root, {recursive:true, force:true, maxRetries:3});
  });
}
