import test from 'node:test';
import './respire-runtime-client.resilience.test.mjs';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { mkdtemp, mkdir, writeFile, rm, chmod } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { createHmac } from 'node:crypto';
import { RuntimeClient, RuntimeError, containsSecret, TIMEOUTS } from './respire-runtime-client.mjs';

const identity = { account_id: 'test-account', instance_id: 'test-instance', generation: 4 };
const health = () => ({ status: 'ready', capabilities: ['auth.handshake.v1'], ...identity });
const errorCode = code => error => error instanceof RuntimeError && error.code === code;
const localToken = ['fixture', 'local', 'token'].join('-');
const leaseToken = ['fixture', 'owner', 'lease'].join('-');

async function fixture(t, respond) {
  const root = await mkdtemp(join(tmpdir(), 'respire-plugin-js-'));
  const calls = [];
  const state = { health: health() };
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const text = Buffer.concat(chunks).toString('utf8');
    const call = { path: req.url, method: req.method, headers: req.headers,
      body: text ? JSON.parse(text) : null };
    calls.push(call);
    const reply = (value, status = 200, headers = {}) => {
      if (!res.destroyed) res.writeHead(status, { 'Content-Type': 'application/json', ...headers }).end(JSON.stringify(value));
    };
    if (respond && await respond(call, reply, state, res)) return;
    reply(req.url === '/v1/health' ? state.health : { ok: true });
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(async () => {
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
    await rm(root, { recursive: true });
  });
  const port = server.address().port;
  const url = `http://127.0.0.1:${port}`;
  await mkdir(join(root, 'runtime'));
  const file = (name, value) => writeFile(join(root, name), value, 'utf8');
  const endpoint = (value = { url, instance_id: identity.instance_id }) =>
    file('runtime/endpoint.json', JSON.stringify(value));
  const client = (options = {}) => new RuntimeClient({ mainDataDir: root, env: {}, ...options });
  return { root, calls, state, url, port, file, endpoint, client };
}

test('endpoint discovery beats environment port, verifies health, and loads the local bearer', async t => {
  const f = await fixture(t);
  await f.endpoint();
  await f.file('runtime/token', localToken);
  await f.file('runtime.json', 'not endpoint metadata');
  const client = f.client({ env: { RSRS_RPC_PORT: '1' } });
  await client.connect();
  await client.recall({ query: 'ordinary text' });
  assert.equal(client.url, f.url);
  assert.deepEqual(f.calls.map(c => c.path), ['/v1/health', '/v1/memories/recall']);
  assert.ok(f.calls.every(c => c.headers.authorization === `Bearer ${localToken}`));
  assert.deepEqual(f.calls[1].body, { query: 'ordinary text' });
});

test('environment bearer wins; missing or unreachable endpoints use environment port', async t => {
  const f = await fixture(t);
  await f.file('runtime/token', 'file-token');
  await f.file('runtime.json', JSON.stringify({ url: 'http://127.0.0.1:1' }));
  const options = { env: { RSRS_RPC_PORT: String(f.port), RSRS_RPC_TOKEN: 'environment-token' } };
  await f.client(options).connect();
  await f.endpoint({ url: 'http://127.0.0.1:1' });
  await f.client(options).connect();
  assert.equal(f.calls.length, 2);
  assert.ok(f.calls.every(c => c.headers.authorization === 'Bearer environment-token'));
});

test('default discovery chooses 15169 without contacting a live Runtime', async t => {
  const f = await fixture(t);
  const client = f.client();
  let target;
  client._send = async base => { target = base; return health(); };
  await client.connect();
  assert.equal(target, 'http://127.0.0.1:15169');
});

test('explicit URLs and ports isolate all local credentials and discovery, including tunnels', async t => {
  const f = await fixture(t);
  await f.file('runtime/endpoint.json', 'invalid JSON');
  await f.file('runtime/token', 'local-token');
  const options = { env: { RSRS_RPC_TOKEN: 'environment-token', RSRS_RPC_PORT: '1' } };
  await f.client({ ...options, url: f.url, token: 'remote-token' }).connect();
  await f.client({ ...options, port: f.port }).connect();
  assert.equal(f.calls[0].headers.authorization, 'Bearer remote-token');
  assert.equal(f.calls[1].headers.authorization, undefined);
  await assert.rejects(f.client({ url: f.url }).queryLog(), errorCode('owner_required'));
  assert.ok(!f.calls.some(c => c.path === '/v1/auth/handshake' || c.path === '/v1/query-log'));
});

test('malformed, nonlocal, stale-identity, and denied endpoints fail closed', async t => {
  const f = await fixture(t, (call, reply, state) => {
    if (state.denied) { reply({}, 401); return true; }
  });
  const options = { env: { RSRS_RPC_PORT: String(f.port) } };
  await f.file('runtime/endpoint.json', '{');
  await assert.rejects(f.client(options).connect(), SyntaxError);
  await f.endpoint({ url: 'https://example.invalid' });
  await assert.rejects(f.client(options).connect(), errorCode('invalid_endpoint'));
  assert.equal(f.calls.length, 0);
  await f.endpoint({ url: f.url, instance_id: 'stale' });
  await assert.rejects(f.client(options).connect(), errorCode('endpoint_mismatch'));
  f.state.denied = true;
  await f.endpoint();
  await assert.rejects(f.client(options).connect(), error => error.status === 401);
  assert.equal(f.calls.length, 2);
});

test('writes pin scope, recheck health, submit expected_scope, and preserve UTF-8 payloads', async t => {
  const f = await fixture(t);
  await f.endpoint();
  const client = f.client();
  const payload = { content: 'Unicode: \u4f60\u597d ' + 'x'.repeat(110000), operation_id: 'op-1' };
  await client.write(payload);
  assert.deepEqual(f.calls.at(-1).body, { ...payload, expected_scope: identity });
  assert.equal(payload.expected_scope, undefined);
  f.state.health.generation += 1;
  await assert.rejects(client.write({ content: 'next' }), errorCode('scope_mismatch'));
  await assert.rejects(client.write({ expected_scope: f.state.health, content: 'repin' }), errorCode('scope_mismatch'));
  assert.equal(f.calls.filter(c => c.method === 'POST').length, 1);
});

test('explicit scope mismatch and missing identity reject writes before submission', async t => {
  const f = await fixture(t);
  await f.endpoint();
  await assert.rejects(f.client({ expectedScope: { ...identity, generation: 8 } }).connect(), errorCode('scope_mismatch'));
  const client = await f.client({ expectedScope: identity }).connect();
  await assert.rejects(client.write({ expected_scope: { ...identity, account_id: 'other' } }), errorCode('scope_mismatch'));
  delete f.state.health.account_id;
  await assert.rejects(f.client().write({ content: 'data' }), errorCode('scope_unavailable'));
  assert.ok(f.calls.every(c => c.method === 'GET'));
});

test('non-object expected scopes reject writes before submission', async t => {
  const f = await fixture(t);
  const client = await f.client({ url: f.url }).connect();
  for (const expectedScope of ['invalid', [], [identity], null, 1, true]) {
    assert.throws(() => f.client({ expectedScope }), errorCode('scope_unavailable'));
    await assert.rejects(client.write({ content: 'ordinary', expected_scope: expectedScope }),
      errorCode('scope_unavailable'));
  }
  assert.equal(f.calls.length, 1);
});

test('endpoint URLs reject empty userinfo before contacting Runtime', async t => {
  const f = await fixture(t);
  for (const url of ['http://@127.0.0.1:1', 'http://:@127.0.0.1:1',
    'http:///@127.0.0.1:1', 'http:///:@127.0.0.1:1']) {
    assert.throws(() => f.client({ url }), errorCode('invalid_url'));
    await f.endpoint({ url });
    await assert.rejects(f.client().connect(), errorCode('invalid_url'));
  }
  assert.equal(f.calls.length, 0);
});

test('optional scope fields survive options, payloads, pinning, and mismatch checks', async t => {
  const f = await fixture(t);
  Object.assign(f.state.health, { space_id: 'test-space', data_dir: '/test/profile' });
  const scope = { ...identity, space_id: 'test-space', data_dir: '/test/profile' };
  for (const options of [{ expectedScope: scope }, {}]) {
    const client = f.client({ url: f.url, ...options });
    await client.write({ content: 'from options or health' });
    assert.deepEqual(f.calls.at(-1).body.expected_scope, scope);
    await client.write({ content: 'from payload', expected_scope: scope });
    assert.deepEqual(f.calls.at(-1).body.expected_scope, scope);
    await client.write({ content: 'partial scope', expected_scope: identity });
    assert.deepEqual(f.calls.at(-1).body.expected_scope, scope);
    for (const key of ['space_id', 'data_dir']) {
      await assert.rejects(client.write({ expected_scope: { ...scope, [key]: 'other' } }), errorCode('scope_mismatch'));
      f.state.health[key] = 'changed';
      await assert.rejects(client.write({ expected_scope: identity }), errorCode('scope_mismatch'));
      f.state.health[key] = scope[key];
    }
  }
  for (const key of ['space_id', 'data_dir']) {
    await assert.rejects(f.client({ url: f.url, expectedScope: { ...scope, [key]: 'other' } }).connect(),
      errorCode('scope_mismatch'));
    const client = await f.client({ url: f.url, expectedScope: scope }).connect();
    f.state.health[key] = 'changed';
    await assert.rejects(client.write({ content: 'stale' }), errorCode('scope_mismatch'));
    f.state.health[key] = scope[key];
  }
  assert.equal(f.calls.filter(c => c.method === 'POST').length, 6);
  delete f.state.health.space_id;
  f.state.health.active_space_id = 'active-space';
  const client = f.client({ url: f.url, expectedScope: scope });
  await client.write({ content: 'explicit space', space_id: scope.space_id, expected_scope: identity });
  assert.deepEqual(f.calls.at(-1).body.expected_scope, scope);
  await assert.rejects(client.write({ expected_scope: { ...scope, space_id: 'other' } }), errorCode('scope_mismatch'));
});

test('query-log mark preserves its strict payload; diary search uses GET', async t => {
  const f = await fixture(t, (call, reply) => {
    if (call.path === '/v1/query-log/mark') {
      reply({}, Object.keys(call.body).every(key => ['request_id', 'ids', 'good', 'source', 'space_id'].includes(key)) ? 200 : 400);
      return true;
    }
  });
  const client = f.client({ url: f.url });
  const payload = { request_id: '00000000-0000-4000-8000-000000000001',
    ids: ['memory-1'], good: true, source: 'model', space_id: 'test-space' };
  await client.request('POST', '/v1/query-log/mark', payload);
  assert.deepEqual(f.calls.at(-1).body, payload);
  await client.request('GET', '/v1/diary/search?query=ordinary');
  assert.equal(f.calls.at(-1).method, 'GET');
  assert.equal(f.calls.at(-1).body, null);
});

test('invalid paths fail before discovery, health, or write preparation', async t => {
  const f = await fixture(t);
  await f.file('runtime/endpoint.json', 'invalid discovery must not be read');
  for (const path of ['https://example.invalid/v1/memories', '/v1/../../other',
    '/v1/escape#fragment', '/v1/../auth/handshake', '/v1/\\other']) {
    await assert.rejects(f.client().request('POST', path, { content: 'ordinary' }), errorCode('invalid_path'));
  }
  assert.equal(f.calls.length, 0);
});

test('explicit and environment port 80 use the normalized origin', async t => {
  const originalFetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = originalFetch; });
  const urls = [];
  globalThis.fetch = async url => {
    urls.push(String(url));
    return new Response(JSON.stringify(health()), { headers: { 'Content-Type': 'application/json' } });
  };
  const f = await fixture(t);
  for (const options of [{ port: 80 }, { env: { RSRS_RPC_PORT: '80' } }]) {
    const client = await f.client(options).connect();
    assert.equal(client.url, 'http://127.0.0.1');
    await client.recall({ query: 'ordinary' });
  }
  assert.equal(urls.length, 4);
  assert.ok(urls.every(url => url.startsWith('http://127.0.0.1/v1/')));
});

test('body cancellation failure preserves HTTP status and its cause', async t => {
  const originalFetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = originalFetch; });
  const cause = new Error('fixture cancellation failed');
  globalThis.fetch = async () => ({ ok: false, status: 409, body: { cancel: async () => { throw cause; } } });
  const f = await fixture(t);
  await assert.rejects(f.client({ url: f.url }).connect(), error =>
    errorCode('http_error')(error) && error.status === 409 && error.cause === cause);
});

test('transport errors preserve the original cause', async t => {
  const originalFetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = originalFetch; });
  const cause = new TypeError('fixture connection failed');
  globalThis.fetch = async () => { throw cause; };
  const f = await fixture(t);
  await assert.rejects(f.client({ url: f.url }).connect(), error =>
    errorCode('transport_error')(error) && error.cause === cause);
});

test('containsSecret blocks nested credentials before discovery without leaking payloads in errors', async t => {
  const f = await fixture(t);
  const credential = 'sk-' + 'a'.repeat(24);
  for (const value of [credential, { api_key: 'synthetic-value' }, ['-----BEGIN PRIVATE KEY-----'],
    'api_key=synthetic-value', { nested: { content: 'Bearer fixture-credential' } }]) {
    assert.equal(containsSecret(value), true);
    await assert.rejects(f.client().write({ content: value }), error =>
      errorCode('contains_secret')(error) && !error.message.includes(credential));
  }
  assert.equal(containsSecret({ content: 'ordinary note', operation_id: 'op-1', secret: null }), false);
  await assert.rejects(f.client().write({ toJSON: () => ({ api_key: 'fixture' }) }), errorCode('contains_secret'));
  for (const text of ['token=x', 'RSRS_RPC_TOKEN=x', 'https://user:fixture@example.invalid',
    'xoxb-' + 'a'.repeat(16), '\u5bc6\u7801\uFF1Ax']) assert.equal(containsSecret(text), true);
  assert.equal(f.calls.length, 0);
});

test('resolve and persistent receipts use encoded /v1/memories paths and preserve errors', async t => {
  const f = await fixture(t, (call, reply) => {
    if (call.path.includes('prefix=ambiguous')) { reply({ detail: 'fixture' }, 409); return true; }
    if (call.path.includes('/receipts/missing')) { reply({}, 404); return true; }
  });
  const client = f.client({ url: f.url });
  await client.resolve('abc &/?');
  await client.receipt('op/with space');
  assert.equal(f.calls[1].path, '/v1/memories/resolve?prefix=abc%20%26%2F%3F');
  assert.equal(f.calls[2].path, '/v1/memories/receipts/op%2Fwith%20space');
  await assert.rejects(client.resolve('ambiguous'), error => error.status === 409);
  await assert.rejects(client.receipt('missing'), error => error.status === 404);
});

test('query-log derives the canonical one-use proof and rejects malformed leases', async t => {
  const secret = Buffer.from(Array.from({ length: 48 }, (_, i) => i));
  const f = await fixture(t, (call, reply) => {
    if (call.path === '/v1/auth/handshake') {
      assert.equal(call.headers.authorization, undefined);
      assert.deepEqual(call.body, { scopes: ['query-log:read'] });
      const proof = call.headers['x-respire-handshake-proof'];
      assert.match(proof, /^rhp1_[a-f0-9]{146}$/);
      const bytes = Buffer.from(proof.slice(5), 'hex');
      assert.deepEqual(bytes.subarray(0, 16), secret.subarray(32));
      assert.ok(Math.abs(Date.now() - Number(bytes.readBigUInt64BE(16))) < 5000);
      assert.equal(bytes[40], 8);
      assert.deepEqual(bytes.subarray(41), createHmac('sha256', secret.subarray(0, 32))
        .update('respire-local-owner-proof-v1\0').update(bytes.subarray(0, 41)).digest());
      reply(f.state.invalidLease ? { access_token: 123 } :
        { access_token: leaseToken, token_type: 'Bearer', expires_in: 30, scopes: ['query-log:read'] });
      return true;
    }
    if (call.path === '/v1/query-log') {
      assert.equal(call.headers.authorization, `Bearer ${leaseToken}`);
      assert.equal(call.headers['x-respire-handshake-proof'], undefined);
    }
  });
  await f.endpoint();
  await f.file('runtime/token', 'ordinary-token');
  const dir = join(f.root, 'runtime', `.owner-credentials-${identity.instance_id}`);
  await mkdir(dir, { mode: 0o700 });
  await writeFile(join(dir, 'secret'), secret, { mode: 0o600 });
  const client = f.client();
  await client.queryLog();
  await client.queryLog();
  const proofs = f.calls.filter(c => c.path === '/v1/auth/handshake').map(c => c.headers['x-respire-handshake-proof']);
  assert.equal(new Set(proofs).size, 2);
  assert.equal(JSON.stringify(f.calls).includes(secret.toString('hex')), false);
  f.state.invalidLease = true;
  await assert.rejects(client.queryLog(), errorCode('invalid_lease'));
  assert.equal(f.calls.filter(c => c.path === '/v1/query-log').length, 2);
  f.state.invalidLease = false;
  if (process.platform !== 'win32') {
    await chmod(join(dir, 'secret'), 0o644);
    await assert.rejects(client.queryLog(), errorCode('owner_permissions'));
  }
});

test('missing owner capability fails without an ordinary Bearer query-log fallback', async t => {
  const f = await fixture(t);
  await f.endpoint();
  f.state.health.capabilities = [];
  await assert.rejects(f.client().queryLog(), errorCode('owner_unavailable'));
  assert.ok(f.calls.every(c => c.path === '/v1/health'));
});

test('endpoint redirects stop discovery without forwarding credentials or trying a different port', async t => {
  const other = await fixture(t);
  const f = await fixture(t, (call, reply) => {
    reply({}, 302, { Location: other.url + '/v1/health' });
    return true;
  });
  await f.endpoint();
  await assert.rejects(f.client({ env: { RSRS_RPC_PORT: String(other.port) } }).connect(), error => error.status === 302);
  assert.equal(f.calls.length, 1);
  assert.equal(other.calls.length, 0);
});

test('tiered budgets apply to health, recall, candidates, and writes with real HTTP timeouts', async t => {
  assert.deepEqual(TIMEOUTS, { health: 3000, recall: 18000, write: 60000 });
  const f = await fixture(t, async (call, reply, state) => {
    if (call.path !== '/v1/health' || state.slowHealth) {
      await new Promise(resolve => setTimeout(resolve, 100));
      reply({ ok: true });
      return true;
    }
  });
  const options = { url: f.url, timeouts: { health: 50, recall: 50, write: 500 } };
  const client = await f.client(options).connect();
  await assert.rejects(client.recall({ query: 'text' }), errorCode('timeout'));
  await client.candidates({ content: 'text' });
  await client.write({ content: 'text' });
  f.state.slowHealth = true;
  await assert.rejects(f.client(options).connect(), errorCode('timeout'));
});

test('redirects never forward credentials; invalid JSON, paths, targets, and HTTP errors surface', async t => {
  let redirected = false;
  const other = await fixture(t, () => { redirected = true; });
  const f = await fixture(t, (call, reply, state, res) => {
    if (call.path === '/v1/redirect') { reply({}, 302, { Location: other.url + '/v1/target' }); return true; }
    if (call.path === '/v1/bad-json') { res.end('{'); return true; }
  });
  const client = f.client({ url: f.url, token: localToken });
  await assert.rejects(client.request('GET', '/v1/redirect'), error => error.status === 302);
  assert.equal(redirected, false);
  await assert.rejects(client.request('GET', '/v1/bad-json'), errorCode('invalid_json'));
  for (const path of ['https://example.invalid/v1/memories', '/v1/../../other', '/v1/escape#fragment']) {
    await assert.rejects(client.request('GET', path), errorCode('invalid_path'));
  }
  assert.throws(() => f.client({ port: 0 }), errorCode('invalid_port'));
  assert.throws(() => f.client({ url: f.url, port: f.port }), errorCode('invalid_target'));
  assert.throws(() => f.client({ url: 'https://user:synthetic@example.invalid' }), errorCode('invalid_url'));
});

test('DELETE without body verifies scope without injecting an HTTP body', async t => {
  const f = await fixture(t, (call, reply) => {
    if (call.method === 'DELETE') {
      assert.equal(call.body, null);
      assert.equal(call.headers['content-type'], undefined);
      reply(undefined, 204);
      return true;
    }
  });
  await f.endpoint();
  const client = f.client();
  await client.request('DELETE', '/v1/memories/mem-1');
  assert.deepEqual(f.calls.map(c => `${c.method} ${c.path}`), [
    'GET /v1/health',
    'GET /v1/health',
    'DELETE /v1/memories/mem-1',
  ]);
});


test('decodes application/problem+json 422 candidate_review_required into structured RuntimeError', async t => {
  const server = createServer((req, res) => {
    if (req.url === '/v1/health') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ...health(), capabilities: ['openapi.v1', 'memories.create_dedup_gate.v1'] }));
      return;
    }
    if (req.url === '/v1/memories' && req.method === 'POST') {
      res.writeHead(422, { 'Content-Type': 'application/problem+json' });
      res.end(JSON.stringify({
        type: 'https://respire.dev/problems/candidate-review-required',
        title: 'Candidate review required',
        status: 422,
        code: 'candidate_review_required',
        detail: 'Qualifying merge or parent candidates must be read first.',
        review_token: 'tok-abc',
        review_session: 'sess-123',
        candidates: { merge: [{ id: 'm1' }], parent: [] },
      }));
      return;
    }
    res.writeHead(404);
    res.end();
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const { port } = server.address();
  const client = new RuntimeClient({ url: `http://127.0.0.1:${port}`, token: localToken });
  await assert.rejects(
    () => client.write({ content: 'hello world', importance: 'important' }),
    err => {
      assert.ok(err instanceof RuntimeError);
      assert.equal(err.status, 422);
      assert.equal(err.code, 'candidate_review_required');
      assert.equal(err.message, 'Qualifying merge or parent candidates must be read first.');
      assert.equal(err.problem.review_token, 'tok-abc');
      assert.equal(err.problem.review_session, 'sess-123');
      assert.deepEqual(err.problem.candidates, { merge: [{ id: 'm1' }], parent: [] });
      return true;
    },
  );
});

test('falls back to http_error when non-2xx response is not JSON', async t => {
  const server = createServer((req, res) => {
    if (req.url === '/v1/health') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(health()));
      return;
    }
    res.writeHead(502, { 'Content-Type': 'text/plain' });
    res.end('Bad Gateway');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const { port } = server.address();
  const client = new RuntimeClient({ url: `http://127.0.0.1:${port}`, token: localToken });
  await assert.rejects(
    () => client.resolve('abc123'),
    err => {
      assert.ok(err instanceof RuntimeError);
      assert.equal(err.status, 502);
      assert.equal(err.code, 'http_error');
      assert.equal(err.problem, null);
      return true;
    },
  );
});

test('containsSecret allows review_token protocol key while rejecting credential keys/values', () => {
  assert.equal(containsSecret({ content: 'safe', review_token: 'hmac.payload' }), false);
  assert.equal(containsSecret({ content: 'safe', review_token: 'sk-1234567890abcdef' }), true);
  assert.equal(containsSecret({ content: 'safe', access_token: 'secret-val' }), true);
});

test('discovery does not fall back on HTTP ProblemDetails colliding with transport_error or timeout codes', async t => {
  for (const collidingCode of ['timeout', 'transport_error']) {
    const f = await fixture(t, (call, reply) => {
      if (call.path === '/v1/health') {
        reply({
          type: 'https://respire.dev/problems/service-unavailable',
          title: 'Service unavailable',
          status: 503,
          code: collidingCode,
          detail: `Simulated ${collidingCode} HTTP problem`,
        }, 503);
        return true;
      }
    });
    await f.endpoint();
    const env = { RSRS_RPC_PORT: String(f.port), RSRS_RPC_TOKEN: localToken };
    await assert.rejects(
      () => f.client({ env }).connect(),
      err => err instanceof RuntimeError && err.status === 503 && err.code === collidingCode,
    );
    assert.deepEqual(f.calls.map(c => `${c.method} ${c.path}`), ['GET /v1/health', 'GET /v1/health']);
  }
});

test('2x2 capability negotiation distinguishes old Runtime (no create_dedup_gate) from new Runtime', async t => {
  for (const hasGate of [false, true]) {
    const f = await fixture(t, (call, reply) => {
      if (call.path === '/v1/health') {
        reply({
          ...health(),
          capabilities: hasGate
            ? ['auth.handshake.v1', 'memories.create_dedup_gate.v1']
            : ['auth.handshake.v1'],
        });
        return true;
      }
      if (call.path === '/v1/memories' && call.method === 'POST') {
        if (!hasGate) {
          reply({ id: 'mem-old-1', content: call.body.content }, 201);
        } else {
          reply({
            type: 'https://respire.dev/problems/candidate-review-required',
            title: 'Candidate review required',
            status: 422,
            code: 'candidate_review_required',
            detail: 'Review candidates before create.',
            review_token: 'tok-new',
            review_session: 'sess-new',
            candidates: { merge: [{ id: 'm1' }], parent: [] },
          }, 422);
        }
        return true;
      }
    });
    await f.endpoint();
    const client = f.client();
    const info = await client.health();
    const supportsGate = info.capabilities.includes('memories.create_dedup_gate.v1');
    assert.equal(supportsGate, hasGate);
    if (!supportsGate) {
      const created = await client.write({ content: 'old runtime write', importance: 'important' });
      assert.equal(created.id, 'mem-old-1');
    } else {
      await assert.rejects(
        () => client.write({ content: 'new runtime write', importance: 'important' }),
        err => err instanceof RuntimeError && err.status === 422 && err.code === 'candidate_review_required'
          && err.problem?.review_token === 'tok-new' && err.problem?.review_session === 'sess-new',
      );
    }
  }
});
