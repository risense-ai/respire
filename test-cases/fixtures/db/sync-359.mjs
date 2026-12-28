// Frozen writer qualification. Start a disposable respire-server and PostgreSQL first.
import assert from 'node:assert/strict';
import {randomBytes, randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {setTimeout as delay} from 'node:timers/promises';
import {withRuntime} from '../../targets.mjs';
import {legacyRoundTrip} from './sync-monolith.mjs';

const [, , binary, port, model] = process.argv;
assert(Number.isInteger(+port) && +port > 1023 && +port <= 65535, 'Supply Runtime path and disposable server port');
const origin = 'http://127.0.0.1:' + Number(port);
const health = await (await fetch(origin + '/health', {redirect: 'error'})).json();
assert.equal(health.source_revision, 'fb370b2a49193db64d2530c9af9a2a3895fd231c');

async function sync(target) {
  const accepted = await target.request({method: 'POST', path: '/v1/sync/trigger', body: {}});
  assert.equal(accepted.status, 202);
  const path = '/v1/operations/' + accepted.data.operation_id;
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const {status, data} = await target.request({method: 'GET', path});
    assert.equal(status, 200);
    if (data.state === 'completed') return;
    assert(['pending', 'running'].includes(data.state), 'Sync ' + data.state);
    await delay(100);
  }
  assert.fail('Sync timed out');
}

async function roundTrip(a, b, content) {
  await sync(a);
  const create = async title => {
    const result = await a.request({method: 'POST', path: '/v1/memories', body: {title, content: title + content, importance: 'trivial'}});
    assert.equal(result.status, 201);
    return result.data.id;
  };
  const parent = await create('parent');
  const path = '/v1/memories/' + await create('child');
  await sync(a);
  await sync(b);
  const get = {method: 'GET', path};
  assert.equal((await b.request(get)).data.content, 'child' + content);
  const edited = await b.request({method: 'PATCH', path, body: {title: 'edited', parent_id: parent}});
  assert.equal(edited.status, 200);
  await sync(b);
  await sync(a);
  const {data} = await a.request(get);
  assert.equal(data.title, 'edited');
  assert.equal(data.parent_id, parent);
  assert.equal(data.content, 'child' + content);
  assert.equal((await a.request({method: 'DELETE', path})).status, 204);
  await sync(a);
  await sync(b);
  assert.equal((await b.request(get)).status, 404);
}

// Only emulate absent endpoints. The unmodified server owns all successful responses.
for (const push of ['/v2/push/batch', '/push/batch', '/push']) {
  const user = 'writer-' + randomUUID();
  const registration = await fetch(origin + '/register', {
    method: 'POST', redirect: 'error', headers: {'content-type': 'application/json'},
    body: JSON.stringify({user, pass_hash: randomBytes(32).toString('hex')})
  });
  assert.equal(registration.status, 200);
  const {token} = await registration.json();
  assert(token);
  const marker = randomUUID();
  const paths = new Set();
  let failure;
  const proxy = createServer(async (req, res) => {
    try {
      const route = req.url.split('?')[0];
      const bytes = await buffer(req);
      assert(!bytes.includes(marker), 'Plaintext body reached sync');
      if ((route === '/sync/capabilities' && push !== '/v2/push/batch') ||
          (route === '/push/batch' && push === '/push')) {
        res.writeHead(404).end('{}');
        return;
      }
      const reply = await fetch(origin + req.url, {
        method: req.method, redirect: 'error', body: bytes.length ? bytes : undefined,
        headers: {authorization: req.headers.authorization, 'content-type': 'application/json'}
      });
      if (reply.ok) paths.add(route);
      res.writeHead(reply.status, {'content-type': 'application/json'}).end(Buffer.from(await reply.arrayBuffer()));
    } catch (error) {
      failure = error;
      res.writeHead(500).end('{}');
    }
  });
  proxy.listen(0, '127.0.0.1');
  await once(proxy, 'listening');
  try {
    const syncAccount = {user, token, urk: randomBytes(32), addr: 'http://127.0.0.1:' + proxy.address().port};
    const device = run => withRuntime(binary, {syntheticReady: true}, run, {syncAccount});
    try {
      const content = 'x'.repeat(501) + marker;
      if (model) await legacyRoundTrip(binary, model, syncAccount, content);
      else await device(a => device(b => roundTrip(a.target, b.target, content)));
    } catch (error) {
      throw failure ?? error;
    }
    if (failure) throw failure;
    assert.deepEqual([...paths].filter(path => path.endsWith('/push') || path.endsWith('/push/batch')), [push]);
    console.log('PASS', push, 'create, read, edit, reparent, delete, body marker absent');
  } finally {
    await new Promise(resolve => proxy.close(resolve));
  }
}
