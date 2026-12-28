// Standalone Runtime acceptance. Every profile and credential is disposable.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {writeFile, rm} from 'node:fs/promises';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {once} from 'node:events';
import {DatabaseSync} from 'node:sqlite';
import {ownedChildFixture} from './owned-child-fixture.mjs';
import {unlockBody} from '../../modern-ready.mjs';

const binary = resolve(process.argv[2]);
const fixtureRuntime = await ownedChildFixture(binary, 'respire-p399-owned-');
const {root, token, base, env, call, health, stable, start, stop, operation, nativeLogout} = fixtureRuntime;
let cloudError, blocked, release;
let mode = 'normal';
const sent = [];
const cloud = createServer(async (req, res) => {
  try {
    const bytes = await buffer(req);
    const path = req.url.split('?')[0];
    sent.push(path);
    assert.equal(req.headers.authorization, 'Bearer synthetic-cloud');
    assert(!bytes.includes(Buffer.from('synthetic local content')));
    if (mode === 'expiry') { res.writeHead(401).end('{}'); return; }
    if (path === '/sync/capabilities') { res.writeHead(404).end('{}'); return; }
    if (path === '/pull') {
      if (mode === 'blocked') {
        blocked?.();
        await new Promise(resolve => { release = resolve; });
      }
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({blobs:[], total:0})); return;
    }
    assert.equal(path, '/push/batch');
    const {items} = JSON.parse(bytes);
    assert.equal(items.length, 1);
    assert.equal(items[0].id, alphaMemory);
    assert(!Object.hasOwn(items[0], 'user'));
    assert.equal(items[0].embedding_enc, '');
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({replaced:[true]}));
  } catch (error) { cloudError = error; res.writeHead(500).end('{}'); }
});
cloud.listen(0, '127.0.0.1');
await once(cloud, 'listening');
const address = 'http://127.0.0.1:' + cloud.address().port;
let alphaMemory;
const hash = text => createHash('sha256').update(text).digest('hex');
const account = hash('alice');

try {
  // Generate only synthetic Vault material outside the serving profile; the
  // actual library must be created by the owned process before login exists.
  const {fixture, session, parentMemory, alpha, beta, select, stores, betaMemory, alphaMemory: initialAlpha} = await fixtureRuntime.prepareSpaces(address);
  alphaMemory = initialAlpha;
  function inspect() {
    return stores.map(path => {
      const db = new DatabaseSync(join(env.RSRS_DATA_DIR, path), {readOnly:true});
      try {
        return {history:db.prepare("SELECT * FROM sync_outbox WHERE state='device_pending' ORDER BY seq").all(),
          scope:JSON.parse(db.prepare("SELECT value FROM meta WHERE key='preview.store.scope.v1'").get().value)};
      } finally { db.close(); }
    });
  }
  const originalHistory = inspect().map(store => store.history);
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), session, {mode:0o600});
  await stable();
  async function unlock() {
    const h = await health();
    await call('/api/runtime/unlock', unlockBody(h.data_dir, h, fixture));
    await stable();
  }
  await unlock();
  const sync = body => call('/v1/sync/trigger', body, 202);
  for (const body of [{}, {space_id:beta, bind_account_id:account}, {space_id:alpha},
    {space_id:alpha, bind_account_id:hash('mallory')}]) await call('/v1/sync/trigger', body, 409);
  assert.equal(sent.length, 0);
  let unblock;
  const waiting = new Promise(resolve => { blocked = resolve; });
  mode = 'blocked';
  const stale = await sync({space_id:alpha, bind_account_id:account});
  await waiting;
  unblock = release;
  await select(beta);
  unblock();
  await operation(stale, 'cancelled');
  mode = 'normal';
  await select(alpha);
  await operation(await sync({space_id:alpha, bind_account_id:account}));
  assert.equal(sent.filter(path => path === '/push/batch').length, 1,
    'Explicit binding captures each eligible head once');
  await call('/v1/memories/' + alphaMemory, {space_id:alpha, content:'synthetic local content edited'}, 200, 'PATCH');
  await operation(await sync({space_id:alpha}));
  if (cloudError) throw cloudError;
  mode = 'expiry';
  const expired = await sync({space_id:alpha});
  const receipt = await operation(expired, 'cancelled');
  await stable();
  await call('/v1/spaces/main/members');
  await call('/v1/memories/' + alphaMemory);
  const sse = await fetch(base + receipt + '/events', {headers:{authorization:'Bearer ' + token}, signal:AbortSignal.timeout(5000)});
  assert.equal(sse.status, 200);
  assert((await sse.text()).includes('event: cancelled'));
  const count = sent.length;
  await call('/v1/sync/trigger', {space_id:alpha}, 409);
  await delay(100);
  assert.equal(sent.length, count);
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), session);
  await unlock();
  mode = 'blocked';
  const waitingLogout = new Promise(resolve => { blocked = resolve; });
  const logoutWorker = await sync({space_id:alpha});
  await waitingLogout;
  unblock = release;
  await nativeLogout();
  unblock();
  await operation(logoutWorker, 'cancelled');
  await stable();
  await call('/v1/memories/' + alphaMemory);
  await call('/v1/sync/trigger', {space_id:alpha}, 409);
  const afterLogout = sent.length;
  await delay(100);
  assert.equal(sent.length, afterLogout);
  const finalStores = inspect();
  assert.deepEqual(finalStores.map(store => store.history), originalHistory);
  assert.equal(finalStores[0].scope.destination, null);
  assert.equal(finalStores[2].scope.destination, null);
  assert.equal(finalStores[1].scope.destination.account, 'alice');
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), '{corrupt');
  await stable();
  await select(beta);
  await call('/v1/memories/' + betaMemory);
  await call('/v1/memories/' + alphaMemory, undefined, 404);
  await select('main');
  await call('/v1/memories/' + parentMemory);
  await call('/v1/memories/' + betaMemory, undefined, 404);
  await select(alpha);
  await stop();
  await start();
  await stable();
  await call('/v1/memories/' + alphaMemory);
  await call('/v1/spaces/main/members');
  await call('/v1/sync/trigger', {space_id:alpha}, 409);
  assert.equal(sent.length, afterLogout);
  console.log('OWNED RUNTIME: fresh local parent + alpha/beta HTTP creation/selection; exact-account alpha bind and encrypted push; stale selection/logout replies cancelled; 401 cancellation + readable receipt/SSE/local reads; stable local identity across login/logout/corruption and cold restart; parent/beta isolated.');
} finally {
  release?.();
  await stop();
  cloud.closeAllConnections();
  await new Promise(resolve => cloud.close(resolve));
  await rm(root, {recursive:true, force:true, maxRetries:3, retryDelay:100});
}
