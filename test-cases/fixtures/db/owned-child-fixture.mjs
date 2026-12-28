// Shared owned-process setup for child binding and selected-sync scenarios.
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {mkdtemp, mkdir, readFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {isolatedEnv, loopbackPort, ownedProcess} from '../../targets.mjs';
import {prepareModernReady} from '../../modern-ready.mjs';

export async function ownedChildFixture(binary, prefix) {
  const root = await mkdtemp(join(tmpdir(), prefix));
  const token = 'synthetic-' + randomUUID();
  const port = await loopbackPort();
  const base = 'http://127.0.0.1:' + port;
  const env = isolatedEnv(root, port, token);
  const local = createHash('sha256').update('local').digest('hex');
  let runtime;

  async function call(path, body, status = 200, method = body === undefined ? 'GET' : 'POST') {
    const response = await fetch(base + path, {method, redirect: 'error', signal: AbortSignal.timeout(15000),
      headers: {authorization: 'Bearer ' + token, connection: 'close', ...(body !== undefined && {'content-type': 'application/json'})},
      ...(body !== undefined && {body: JSON.stringify(body)})});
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
      '--data-dir', env.RSRS_DATA_DIR], {cwd: root, env, stdio: ['ignore', 'pipe', 'pipe']});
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
      if (['completed', 'cancelled', 'failed'].includes(result.state)) {
        assert.equal(result.state, expected, JSON.stringify(result));
        return path;
      }
      await delay(25);
    }
    throw new Error('Operation timed out');
  }
  async function nativeLogout() {
    const child = ownedProcess(binary, ['--host-soft-logout-internal'], {cwd: root, env, stdio: ['pipe', 'pipe', 'pipe']});
    const chunks = [], errors = [];
    child.child.stdout.on('data', bytes => chunks.push(bytes));
    child.child.stderr.on('data', bytes => errors.push(bytes));
    child.child.stdin.end(randomUUID());
    const result = await child.closed;
    assert.equal(result.code, 0, 'native logout: ' + Buffer.concat(errors).toString().slice(-2000));
    assert.equal(JSON.parse(Buffer.concat(chunks)).status, 'completed');
  }
  async function prepareSpaces(address) {
    // Synthetic Vault material stays outside the serving profile. The actual
    // parent and both children are created through the owned HTTP API.
    const fixtureProfile = join(root, 'fixture');
    await mkdir(fixtureProfile);
    const fixture = await prepareModernReady(root, {...env, RSRS_DATA_DIR: fixtureProfile}, token,
      {syncAccount: {addr: address, user: 'alice', token: 'synthetic-cloud'}});
    const session = await readFile(join(fixtureProfile, 'session.json'));
    env.RSRS_M3_DIR = join(root, 'empty-models');
    env.RSRS_NO_AUTOSYNC = '1';
    await mkdir(env.RSRS_DATA_DIR);
    await start();
    const cold = await call('/v1/health');
    await call('/v1/library/create', {instance_id: cold.instance_id, generation: cold.generation,
      data_dir: cold.data_dir}, 201);
    await stable();
    const createMemory = async (space, title) => (await call('/v1/memories',
      {space_id: space, title, content: 'synthetic local content ' + title, importance: 'trivial'}, 201)).id;
    const parentMemory = await createMemory('main', 'parent');
    const alpha = (await call('/v1/spaces', {name: 'alpha'}, 201)).id;
    const beta = (await call('/v1/spaces', {name: 'beta'}, 201)).id;
    const select = id => call('/v1/spaces/' + id, {active: true}, 200, 'PATCH');
    await select(beta);
    const betaMemory = await createMemory(beta, 'beta');
    await select(alpha);
    const alphaMemory = await createMemory(alpha, 'alpha');
    const stores = ['rsrs.db', ...[alpha, beta].map(id => '.respire-local-spaces-v1/' + id + '/onememory.db')];
    return {fixture, session, parentMemory, alpha, beta, select, alphaMemory, betaMemory, stores};
  }
  return {root, token, base, env, call, health, stable, start, operation, nativeLogout, prepareSpaces,
    stop: () => runtime?.stop()};
}
