// Real-binary admission regressions. The fixture owns every profile and port.
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {mkdtemp, mkdir, readFile, writeFile, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {once} from 'node:events';
import {DatabaseSync} from 'node:sqlite';
import {isolatedEnv, loopbackPort, ownedProcess} from '../../targets.mjs';
import {prepareModernReady, unlockBody} from '../../modern-ready.mjs';

const binary = resolve(process.argv[2]);
const scenario = process.argv[3];
assert(['automatic', 'manual-child', 'manual-boundary', 'manual-logout'].includes(scenario));
const root = await mkdtemp(join(tmpdir(), 'respire-sync-admission-'));
const token = 'synthetic-' + randomUUID();
const port = await loopbackPort();
const base = 'http://127.0.0.1:' + port;
const env = isolatedEnv(root, port, token);
let runtime, cloudError, blocked, release, alphaMemory;
let mode = 'normal';
const sent = [];
const cloud = createServer(async (req, res) => {
  try {
    const bytes = await buffer(req);
    const path = req.url.split('?')[0];
    sent.push(path);
    assert.equal(req.headers.authorization, 'Bearer synthetic-cloud');
    assert(!bytes.includes(Buffer.from('synthetic local content')));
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
const hash = text => createHash('sha256').update(text).digest('hex');
const local = hash('local'), account = hash('alice');

async function call(path, body, status = 200, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + path, {method, redirect:'error', signal:AbortSignal.timeout(15000),
    headers:{authorization:'Bearer ' + token, connection:'close', ...(body !== undefined && {'content-type':'application/json'})},
    ...(body !== undefined && {body:JSON.stringify(body)})});
  const text = await response.text();
  assert.equal(response.status, status, path + ': ' + text.slice(0, 400));
  return text ? JSON.parse(text) : null;
}
async function health() {
  const h = await call('/api/health');
  assert.equal(h.pid, runtime.child.pid);
  return h;
}
async function stable() {
  assert.equal((await health()).account_id, local);
  assert.equal((await call('/v1/health')).account_id, local);
}
async function legacySync() {
  const h = await health();
  const scope = {account_id:h.account_id, instance_id:h.instance_id, generation:h.generation};
  return call('/api/rpc', {v:1, id:randomUUID(), method:'cli.exec', args:['--json','sync'], scope});
}
async function start() {
  runtime = ownedProcess(binary, ['serve', '--foreground', '--host', '127.0.0.1', '--port', String(port),
    '--data-dir', env.RSRS_DATA_DIR], {cwd:root, env, stdio:['ignore','pipe','pipe']});
  let diagnostic = '';
  for (const stream of [runtime.child.stdout, runtime.child.stderr]) stream.on('data', bytes => {
    diagnostic = (diagnostic + bytes.toString()).slice(-6000);
  });
  for (let i = 0; i < 600; i++) {
    try {
      runtime.assertRunning();
      if ((await health()).startup_complete) return;
    } catch (error) {
      if (runtime.child.exitCode !== null) throw new Error('Owned Runtime exited: ' + diagnostic);
      if (error.cause?.code !== 'ECONNREFUSED') throw error;
    }
    await delay(50);
  }
  throw new Error('Owned startup timeout: ' + diagnostic);
}
async function operation(accepted) {
  for (let i = 0; i < 400; i++) {
    const result = await call('/v1/operations/' + accepted.operation_id);
    if (['completed','cancelled','failed'].includes(result.state)) {
      assert.equal(result.state, 'completed', JSON.stringify(result));
      return;
    }
    await delay(25);
  }
  throw new Error('Operation timed out');
}
async function createMemory(space, title) {
  return (await call('/v1/memories', {space_id:space, title, content:'synthetic local content ' + title,
    importance:'trivial'}, 201)).id;
}
async function nativeLogout() {
  const child = ownedProcess(binary, ['--host-soft-logout-internal'], {cwd:root, env, stdio:['pipe','pipe','pipe']});
  const chunks = [], errors = [];
  child.child.stdout.on('data', bytes => chunks.push(bytes));
  child.child.stderr.on('data', bytes => errors.push(bytes));
  child.child.stdin.end(randomUUID());
  const result = await child.closed;
  assert.equal(result.code, 0, 'native logout: ' + Buffer.concat(errors).toString().slice(-2000));
  assert.equal(JSON.parse(Buffer.concat(chunks)).status, 'completed');
}
try {
  const fixtureProfile = join(root, 'fixture');
  await mkdir(fixtureProfile);
  const fixture = await prepareModernReady(root, {...env, RSRS_DATA_DIR:fixtureProfile}, token,
    {syncAccount:{addr:address, user:'alice', token:'synthetic-cloud'}});
  const session = await readFile(join(fixtureProfile, 'session.json'));
  env.RSRS_M3_DIR = join(root, 'empty-models');
  env.RSRS_NO_AUTOSYNC = '1';
  await mkdir(env.RSRS_DATA_DIR);
  await start();
  const cold = await call('/v1/health');
  await call('/v1/library/create', {instance_id:cold.instance_id, generation:cold.generation,
    data_dir:cold.data_dir}, 201);
  await stable();
  const parentMemory = await createMemory('main', 'parent');
  const alpha = (await call('/v1/spaces', {name:'alpha'}, 201)).id;
  const beta = (await call('/v1/spaces', {name:'beta'}, 201)).id;
  const select = id => call('/v1/spaces/' + id, {active:true}, 200, 'PATCH');
  await select(beta);
  await createMemory(beta, 'beta');
  await select(alpha);
  alphaMemory = await createMemory(alpha, 'alpha');
  const stores = ['rsrs.db', ...[alpha, beta].map(id => '.respire-local-spaces-v1/' + id + '/onememory.db')];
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
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), session, {mode:0o600});
  const h = await health();
  await call('/api/runtime/unlock', unlockBody(h.data_dir, h, fixture));
  const sync = body => call('/v1/sync/trigger', body, 202);
  await operation(await sync({space_id:alpha, bind_account_id:account}));
  const history = inspect().map(store => store.history);
  const pushed = sent.filter(path => path === '/push/batch').length;
  if (scenario !== 'manual-logout') {
    if (scenario === 'automatic') {
      await runtime.stop();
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
    mode = 'blocked';
    const pending = legacySync();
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
    console.log('PASS manual logout: native logout during delayed pull; stale reply rejected; local read survives; zero later sends');
  }
  if (cloudError) throw cloudError;
} finally {
  release?.();
  await runtime?.stop();
  cloud.closeAllConnections();
  await new Promise(resolve => cloud.close(resolve));
  await rm(root, {recursive:true, force:true, maxRetries:3, retryDelay:100});
}
