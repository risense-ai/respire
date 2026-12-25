import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { RuntimeClient, RuntimeError } from './respire-runtime-client.mjs';

const health = { status: 'ready', capabilities: [], account_id: 'account', instance_id: 'instance', generation: 1 };
const problem = (retryable = true) => ({ code: 'runtime_unavailable', phase: 'queue_timeout', retryable });

async function server(t, respond) {
  const calls = [];
  const listener = createServer((req, res) => {
    calls.push(req.url);
    req.resume();
    const reply = (value, status = 200) => res.writeHead(status, { 'content-type': 'application/problem+json' }).end(JSON.stringify(value));
    respond(req, reply, calls);
  });
  await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
  t.after(async () => { listener.closeAllConnections(); await new Promise(resolve => listener.close(resolve)); });
  return { calls, client: options => new RuntimeClient({ url: `http://127.0.0.1:${listener.address().port}`, ...options }) };
}

test('health retries once after backoff, while persistent and nonretryable 503 retain both phases', async t => {
  for (const mode of ['recover', 'persistent', 'nonretryable']) {
    const f = await server(t, (_req, reply, calls) => {
      if (mode === 'recover' && calls.length === 2) reply(health);
      else reply(problem(mode !== 'nonretryable'), 503);
    });
    const start = Date.now();
    if (mode === 'recover') await f.client().connect();
    else await assert.rejects(f.client().connect(), error => {
      assert.equal(error.phase, 'connect_health');
      assert.equal(error.serverPhase, 'queue_timeout');
      return error instanceof RuntimeError && error.code === 'runtime_unavailable' && error.status === 503;
    });
    assert.equal(f.calls.length, mode === 'nonretryable' ? 1 : 2);
    if (mode !== 'nonretryable') assert.ok(Date.now() - start >= 150);
  }
});

test('health honors remaining budget and cancels during backoff', async t => {
  const controller = new AbortController();
  const f = await server(t, (_req, reply) => { reply(problem(), 503); });
  await assert.rejects(f.client({ timeouts: { health: 100 } }).connect(), error => error.status === 503);
  assert.equal(f.calls.length, 1);
  const pending = f.client({ signal: controller.signal }).connect();
  const timer = setTimeout(() => controller.abort(), 50);
  t.after(() => clearTimeout(timer));
  await assert.rejects(pending, error => error.code === 'cancelled' && error.phase === 'connect_health');
  assert.equal(f.calls.length, 2);
});

test('pre-aborted and in-flight signals cancel requests without replay', async t => {
  const controller = new AbortController();
  const f = await server(t, (req, reply) => { if (req.url === '/v1/health') reply(health); });
  const client = f.client({ signal: controller.signal });
  await client.connect();
  const pending = client.recall({ query: 'ordinary fixture' });
  const timer = setTimeout(() => controller.abort(), 30);
  t.after(() => clearTimeout(timer));
  await assert.rejects(pending, error => error.code === 'cancelled' && error.phase === 'request');
  const count = f.calls.length;
  await assert.rejects(client.recall({ query: 'already cancelled' }), error => error.code === 'cancelled');
  assert.equal(f.calls.length, count);
});

test('a deadline exhausted during backoff never starts another request', async t => {
  const realNow = Date.now;
  let offset = 0;
  t.mock.method(Date, 'now', () => realNow() + offset);
  let timer;
  const f = await server(t, (_req, reply) => {
    reply(problem(), 503);
  });
  t.after(() => clearTimeout(timer));
  const client = f.client({ timeouts: { health: 500 } });
  const send = client._send.bind(client);
  let attempts = 0;
  client._send = async (...args) => {
    attempts++;
    try {
      return await send(...args);
    } finally {
      timer = setTimeout(() => { offset = 1000; }, 20);
    }
  };
  await assert.rejects(client.connect(), error => error.code === 'timeout' && error.phase === 'connect_health');
  assert.equal(attempts, 1);
  assert.equal(f.calls.length, 1);
});

test('prewrite health retries at most once and failed writes are never retried', async t => {
  let denyHealth = false;
  const f = await server(t, (req, reply) => {
    if (req.url === '/v1/health') reply(denyHealth ? problem() : health, denyHealth ? 503 : 200);
    else reply({ code: 'memory_write_outcome_unknown', phase: 'commit_unknown' }, 409);
  });
  const client = f.client();
  await client.connect();
  denyHealth = true;
  await assert.rejects(client.write({ content: 'ordinary fixture' }), error => error.phase === 'prewrite_health');
  assert.equal(f.calls.length, 3);
  assert.ok(f.calls.every(path => path === '/v1/health'));
  denyHealth = false;
  await assert.rejects(client.write({ content: 'ordinary fixture' }), error => {
    assert.equal(error.phase, 'request');
    assert.equal(error.serverPhase, 'commit_unknown');
    return error.status === 409;
  });
  assert.equal(f.calls.filter(path => path === '/v1/memories').length, 1);
});
