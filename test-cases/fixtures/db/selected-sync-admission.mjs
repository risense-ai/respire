// Real-binary admission regressions. The fixture owns every profile and port.
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {mkdir, readFile, writeFile, rm} from 'node:fs/promises';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {once} from 'node:events';
import {DatabaseSync} from 'node:sqlite';
import {ownedChildFixture} from './owned-child-fixture.mjs';
import {prepareModernReady, unlockBody} from '../../modern-ready.mjs';

const binary = resolve(process.argv[2]);
const scenario = process.argv[3];
assert(['automatic', 'manual-child', 'manual-boundary', 'manual-logout', 'history-logout', 'child-reset', 'parent-reset', 'wrong-account-reset', 'v1-reset', 'v1-missing-reset'].includes(scenario));
const fixtureRuntime = await ownedChildFixture(binary, 'respire-sync-admission-');
const {root, token, env, call, health, stable, start, stop, operation, nativeLogout} = fixtureRuntime;
let cloudError, blocked, release, alphaMemory;
let mode = 'normal';
let rejectPush = false;
let cloudCursor = scenario === 'v1-reset' ? 77 : 0;
const sent = [];
const pulls = [];
const cloud = createServer(async (req, res) => {
  try {
    const bytes = await buffer(req);
    const path = req.url.split('?')[0];
    sent.push(path);
    assert.equal(req.headers.authorization, 'Bearer synthetic-cloud');
    assert(!bytes.includes(Buffer.from('synthetic local content')));
    if (path === '/sync/capabilities') {
      if (mode === 'blocked-capabilities') {
        blocked?.();
        await new Promise(resolve => { release = resolve; });
      }
      res.writeHead(404).end('{}'); return;
    }
    if (path === '/pull') {
      pulls.push(req.url);
      if (mode === 'blocked') {
        blocked?.();
        await new Promise(resolve => { release = resolve; });
      }
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({blobs:[], total:0, cursor:cloudCursor})); return;
    }
    assert.equal(path, '/push/batch');
    const {items} = JSON.parse(bytes);
    assert.equal(items.length, 1);
    assert.equal(items[0].id, alphaMemory);
    assert(!Object.hasOwn(items[0], 'user'));
    assert.equal(items[0].embedding_enc, '');
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({replaced:[!rejectPush]}));
  } catch (error) { cloudError = error; res.writeHead(500).end('{}'); }
});
cloud.listen(0, '127.0.0.1');
await once(cloud, 'listening');
const address = 'http://127.0.0.1:' + cloud.address().port;
const hash = text => createHash('sha256').update(text).digest('hex');
const account = hash('alice');

async function legacySync() {
  return legacyCommand(['sync']);
}
async function legacyCommand(args) {
  const h = await health();
  const scope = {account_id:h.account_id, instance_id:h.instance_id, generation:h.generation};
  return call('/api/rpc', {v:1, id:randomUUID(), method:'cli.exec', args:['--json',...args], scope});
}
try {
  const {fixture, session, parentMemory, alpha, beta, select, stores, alphaMemory: initialAlpha} = await fixtureRuntime.prepareSpaces(address);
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
  function outbox(index) {
    const db = new DatabaseSync(join(env.RSRS_DATA_DIR, stores[index]), {readOnly:true});
    try { return db.prepare('SELECT * FROM sync_outbox ORDER BY seq').all(); }
    finally { db.close(); }
  }
  function cursor(index) {
    const db = new DatabaseSync(join(env.RSRS_DATA_DIR, stores[index]), {readOnly:true});
    try { return db.prepare("SELECT value FROM meta WHERE key='sync_cursor'").get()?.value; }
    finally { db.close(); }
  }
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), session, {mode:0o600});
  const h = await health();
  await call('/api/runtime/unlock', unlockBody(h.data_dir, h, fixture));
  const sync = body => call('/v1/sync/trigger', body, 202);
  await operation(await sync({space_id:alpha, bind_account_id:account}));
  const history = inspect().map(store => store.history);
  const pushed = sent.filter(path => path === '/push/batch').length;
  if (['child-reset', 'parent-reset', 'wrong-account-reset', 'v1-reset', 'v1-missing-reset'].includes(scenario)) {
    const index = scenario === 'parent-reset' ? 0 : 1;
    const resetSpace = index === 1 ? alpha : 'main';
    if (index === 0) {
      await select('main');
      alphaMemory = parentMemory;
      await operation(await sync({space_id:'main', bind_account_id:account}));
    }
    await call('/v1/memories/' + alphaMemory, {space_id:resetSpace,
      content:'synthetic local content deferred reset edit'}, 200, 'PATCH');
    assert(outbox(index).some(row => row.state === 'unsealed'));
    if (scenario === 'v1-missing-reset') {
      rejectPush = true;
      await operation(await sync({space_id:alpha}), 'failed');
      assert(outbox(index).some(row => row.state === 'legacy_rejected'));
      assert(!outbox(index).some(row => ['unsealed', 'pending'].includes(row.state)));
    }
    const others = [0, 1, 2].filter(value => value !== index);
    const siblings = others.map(outbox);
    const requests = sent.length;
    const preserved = outbox(index).filter(row => ['device_pending', 'legacy'].includes(row.state));
    const original = [0, 1, 2].map(outbox);
    if (scenario === 'v1-reset') assert.equal(cursor(index), '77');
    if (scenario === 'wrong-account-reset') {
      const bobRoot = join(root, 'bob-source');
      const bobProfile = join(bobRoot, 'profile');
      await mkdir(bobProfile, {recursive:true});
      const bob = await prepareModernReady(bobRoot, {...env, RSRS_DATA_DIR:bobProfile}, token,
        {syncAccount:{addr:address, user:'bob', token:'synthetic-cloud'}});
      await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), await readFile(join(bobProfile, 'session.json')));
      const h = await health();
      await call('/api/runtime/unlock', unlockBody(h.data_dir, h, bob));
    }
    const h = await health();
    const scope = {account_id:h.account_id, instance_id:h.instance_id, generation:h.generation};
    const result = await call('/api/rpc', {v:1, id:randomUUID(), method:'cli.exec', args:['--json','sync-reset'], scope});
    if (scenario === 'wrong-account-reset') {
      assert.notEqual(result.exit, 0, 'wrong-account reset must refuse before sealing');
      assert.equal(result.envelope?.status, 'fail', JSON.stringify(result));
      assert(result.envelope.errors.some(error => /destination changed|explicit binding required/.test(error)),
        'reset did not report its binding authority refusal');
      assert.deepEqual([0, 1, 2].map(outbox), original, 'wrong-account reset changed queue bytes');
      assert.equal(sent.length, requests, 'wrong-account reset contacted cloud');
      await stable();
      await call('/v1/memories/' + alphaMemory);
      console.log('PASS wrong-account-reset: Bob cannot seal or requeue Alice-bound edits; exact queues and local readiness preserved');
    } else if (scenario === 'v1-missing-reset') {
      assert.equal(result.envelope?.status, 'ok', JSON.stringify(result));
      assert.equal(sent.length, requests, 'reset contacted cloud');
      const pushes = sent.filter(path => path === '/push/batch').length;
      assert.deepEqual([0, 1, 2].map(outbox), original, 'reset changed rejection or sibling evidence');
      await operation(await sync({space_id:alpha}));
      await operation(await sync({space_id:alpha}));
      assert.equal(sent.filter(path => path === '/push/batch').length, pushes, 'reset reuploaded rejected bytes');
      assert.deepEqual([0, 1, 2].map(outbox), original);
      await call('/v1/memories/' + alphaMemory);
      console.log('PASS v1-missing-reset: absent restored-server winner reconciled; rejection bytes retained; zero rejected reuploads');
    } else {
    assert.equal(result.envelope?.command, 'sync-reset', JSON.stringify(result));
    assert.equal(result.envelope.status, 'ok', JSON.stringify(result));
    assert.equal(outbox(index).filter(row => row.state === 'unsealed').length, 0,
      'explicit reset left the selected edit unsealed');
    assert(outbox(index).some(row => row.state === 'pending'));
    assert.deepEqual(others.map(outbox), siblings, 'reset touched a sibling queue');
    assert.deepEqual(inspect().map(store => store.history), history);
    assert.equal(sent.length, requests, 'reset contacted cloud');
    assert.deepEqual(outbox(index).filter(row => preserved.some(old => old.op_id === row.op_id)), preserved,
      'reset rewrote pre-existing ciphertext or device evidence');
    if (scenario === 'v1-reset') {
      cloudCursor = 3;
      const before = pulls.length;
      await operation(await sync({space_id:alpha}));
      assert.equal(pulls[before], '/pull', 'reset reused the previous V1 cursor');
      assert.equal(cursor(index), '3');
    }
    await call('/v1/memories/' + alphaMemory);
    console.log(scenario === 'v1-reset'
      ? 'PASS v1-reset: reset sent zero requests; lower cursor 3 completed after 77; ciphertext evidence and siblings preserved'
      : 'PASS ' + scenario + ': selected edit sealed and requeued; sibling queues and device history unchanged; reset sent zero requests');
    }
  } else if (!['manual-logout', 'history-logout'].includes(scenario)) {
    if (scenario === 'automatic') {
      await stop();
      delete env.RSRS_NO_AUTOSYNC;
      await start();
      const restarted = await health();
      await call('/api/runtime/unlock', unlockBody(restarted.data_dir, restarted, fixture));
    }
    await call('/v1/memories/' + alphaMemory, {space_id:alpha,
      content:'synthetic local content automatic'}, 200, 'PATCH');
    if (scenario === 'manual-child' || scenario === 'manual-boundary') {
      let result;
      if (scenario === 'manual-boundary') {
        const boundary = Math.max(...outbox(1).map(row => row.seq));
        const waiting = new Promise(resolve => { blocked = resolve; });
        mode = 'blocked';
        const pending = legacySync();
        pending.catch(() => {});
        await Promise.race([waiting, delay(10000).then(() => {throw new Error('missing delayed child pull');})]);
        await call('/v1/memories/' + alphaMemory, {space_id:alpha,
          content:'synthetic local content after captured boundary'}, 200, 'PATCH');
        const future = outbox(1).filter(row => row.seq > boundary);
        assert(future.length > 0);
        mode = 'normal';
        release();
        const first = await pending;
        assert.equal(first.envelope?.summary?.pushed, 1, JSON.stringify(first));
        assert.equal(first.envelope.summary.pending, 1);
        assert.deepEqual(outbox(1).filter(row => row.seq > boundary), future,
          'the admitted worker crossed its captured outgoing boundary');
        assert.equal(sent.filter(path => path === '/push/batch').length, pushed + 1);
        result = await legacySync();
      } else {
        result = await legacySync();
      }
      // The fake cloud deliberately retains no rows, so count verification
      // reports the existing warning after a successful acknowledgement.
      assert.equal(result.envelope?.command, 'sync', JSON.stringify(result));
      assert.equal(result.envelope.summary.pushed, 1);
      assert.equal(result.envelope.summary.pending, 0);
      assert.equal(result.envelope.summary.local_total, 1);
      assert.equal(result.envelope.status, 'warn');
    }
    for (let i = 0; i < 400 && sent.filter(path => path === '/push/batch').length === pushed; i++) await delay(25);
    assert.equal(sent.filter(path => path === '/push/batch').length, pushed + (scenario === 'manual-boundary' ? 2 : 1),
      'automatic sync must upload the bound active alpha edit');
    for (let i = 0; i < 100; i++) {
      const db = new DatabaseSync(join(env.RSRS_DATA_DIR, stores[1]), {readOnly:true});
      let count;
      try { count = db.prepare("SELECT count(*) AS n FROM sync_outbox WHERE state IN ('pending','unsealed')").get().n; }
      finally { db.close(); }
      if (!count) break;
      assert(i < 99, 'automatic receipt did not settle');
      await delay(20);
    }
    assert.deepEqual(inspect().map(store => store.history), history);
    assert.equal(inspect()[0].scope.destination, null);
    assert.equal(inspect()[2].scope.destination, null);
    console.log('PASS ' + scenario + ': bound alpha edit uploaded; parent/beta and device history unchanged');
  } else {
    // Independently reproduce the manual fence with a bound parent.
    await select('main');
    alphaMemory = parentMemory;
    await operation(await sync({space_id:'main', bind_account_id:account}));
    await call('/v1/memories/' + parentMemory, {content:'synthetic local content manual'}, 200, 'PATCH');
    const waiting = new Promise(resolve => { blocked = resolve; });
    mode = scenario === 'history-logout' ? 'blocked-capabilities' : 'blocked';
    const pending = scenario === 'history-logout'
      ? legacyCommand(['sync-history', '--remote']) : legacySync();
    pending.catch(() => {});
    await Promise.race([waiting, pending.then(value => {throw new Error('manual sync did not reach cloud: ' + JSON.stringify(value));}),
      delay(10000).then(() => {throw new Error('manual sync did not reach delayed pull');})]);
    const sends = sent.length;
    const pendingRows = outbox(0);
    assert(pendingRows.some(row => ['pending', 'unsealed'].includes(row.state)));
    const beforeLogout = Date.now();
    try { await nativeLogout(); } finally { release?.(); }
    assert(Date.now() - beforeLogout < 3000, 'logout waited for network');
    const result = await pending;
    assert(!result.ok || result.exit !== 0, 'stale manual sync reported success');
    assert.equal(result.envelope?.summary?.pushed ?? 0, 0, 'stale manual sync acknowledged work');
    await stable();
    await call('/v1/memories/' + parentMemory);
    await delay(100);
    assert.equal(sent.length, sends, 'stale manual worker sent after logout');
    assert.deepEqual(outbox(0), pendingRows, 'stale reply changed the retained parent outbox');
    await call('/v1/sync/trigger', {space_id:'main'}, 409);
    if (scenario === 'history-logout') {
      assert.equal((await legacyCommand(['sync-conflicts'])).envelope?.command, 'sync-conflicts');
      assert.equal((await legacyCommand(['sync-history'])).envelope?.command, 'sync-history');
      assert.equal(sent.length, sends, 'local inspection contacted cloud after logout');
    }
    console.log('PASS ' + scenario + ': native logout during delayed request; stale reply rejected; local inspection survives; zero later sends');
  }
  if (cloudError) throw cloudError;
} finally {
  release?.();
  await stop();
  cloud.closeAllConnections();
  await new Promise(resolve => cloud.close(resolve));
  await rm(root, {recursive:true, force:true, maxRetries:3, retryDelay:100});
}
