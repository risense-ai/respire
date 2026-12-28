// Standalone Runtime acceptance. Every profile and credential is disposable.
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
const root = await mkdtemp(join(tmpdir(), 'respire-p399-owned-'));
const token = 'synthetic-' + randomUUID();
const port = await loopbackPort();
const base = 'http://127.0.0.1:' + port;
const env = isolatedEnv(root, port, token);
let runtime, cloudError, blocked, release;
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
  const endpoint = JSON.parse(await readFile(join(env.RSRS_DATA_DIR, 'runtime', 'endpoint.json')));
  assert.equal(endpoint.pid, h.pid);
  assert.equal(endpoint.instance_id, h.instance_id);
  assert.equal(endpoint.account_id, h.account_id);
  assert.equal(endpoint.url, base);
  return h;
}
async function stable() {
  assert.equal((await health()).account_id, local);
  assert.equal((await call('/v1/health')).account_id, local);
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
      const h = await call('/api/health');
      if (h.startup_complete) { assert.equal(h.pid, runtime.child.pid); return h; }
    } catch (error) {
      if (runtime.child.exitCode !== null) throw new Error('Owned Runtime exited: ' + diagnostic);
      if (error.cause?.code !== 'ECONNREFUSED') throw error;
    }
    await delay(50);
  }
  throw new Error('Owned startup timeout: ' + diagnostic);
}
async function operation(accepted, expected = 'completed') {
  const path = '/v1/operations/' + accepted.operation_id;
  for (let i = 0; i < 400; i++) {
    const result = await call(path);
    if (['completed','cancelled','failed'].includes(result.state)) {
      assert.equal(result.state, expected, JSON.stringify(result));
      return path;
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
  const chunks = [];
  const errors = [];
  child.child.stdout.on('data', bytes => chunks.push(bytes));
  child.child.stderr.on('data', bytes => errors.push(bytes));
  child.child.stdin.end(randomUUID());
  const result = await child.closed;
  assert.equal(result.code, 0, 'native logout: ' + Buffer.concat(errors).toString().slice(-2000));
  assert.equal(JSON.parse(Buffer.concat(chunks)).status, 'completed');
}
try {
  // Generate only synthetic Vault material outside the serving profile; the
  // actual library must be created by the owned process before login exists.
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
  const betaMemory = await createMemory(beta, 'beta');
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
  await runtime.stop();
  await start();
  await stable();
  await call('/v1/memories/' + alphaMemory);
  await call('/v1/spaces/main/members');
  await call('/v1/sync/trigger', {space_id:alpha}, 409);
  assert.equal(sent.length, afterLogout);
  console.log('OWNED RUNTIME: fresh local parent + alpha/beta HTTP creation/selection; exact-account alpha bind and encrypted push; stale selection/logout replies cancelled; 401 cancellation + readable receipt/SSE/local reads; stable local identity across login/logout/corruption and cold restart; parent/beta isolated.');
} finally {
  release?.();
  await runtime?.stop();
  cloud.closeAllConnections();
  await new Promise(resolve => cloud.close(resolve));
  await rm(root, {recursive:true, force:true, maxRetries:3, retryDelay:100});
}
