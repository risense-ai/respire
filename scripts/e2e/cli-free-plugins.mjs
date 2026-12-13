import assert from 'node:assert/strict';
import {access} from 'node:fs/promises';
import {join} from 'node:path';
import {
  RuntimeClient,
  RuntimeError,
  containsSecret,
} from '../../packages/plugin-runtime-clients/js/respire-runtime-client.mjs';

async function assertAbsent(path) {
  await assert.rejects(
    () => access(path),
    err => err && err.code === 'ENOENT',
    `Expected no CLI binary at ${path}`,
  );
}

async function callMcpShow(client, memoryId) {
  assert.ok(client.url, 'RuntimeClient must connect before calling /mcp');
  assert.ok(client.token, 'RuntimeClient must hold bearer token for /mcp');
  const headers = {
    authorization: `Bearer ${client.token}`,
    'content-type': 'application/json',
    accept: 'application/json',
  };
  const postMcp = async payload => {
    const res = await fetch(`${client.url}/mcp`, {
      method: 'POST',
      redirect: 'error',
      signal: AbortSignal.timeout(15_000),
      headers,
      body: JSON.stringify(payload),
    });
    assert.equal(res.status, 200, `MCP ${payload.method} returned HTTP ${res.status}`);
    return res.json();
  };

  const init = await postMcp({
    jsonrpc: '2.0',
    id: 'cli-free-init',
    method: 'initialize',
    params: {
      protocolVersion: '2025-03-26',
      capabilities: {},
      clientInfo: {name: 'cli-free-e2e', version: '1'},
    },
  });
  assert.ok(init?.result?.capabilities?.tools, 'MCP initialize missing tools capability');

  const list = await postMcp({
    jsonrpc: '2.0',
    id: 'cli-free-list',
    method: 'tools/list',
    params: {},
  });
  assert.ok(
    list?.result?.tools?.some(t => t.name === 'memory_show'),
    'MCP tools/list missing memory_show',
  );

  const show = await postMcp({
    jsonrpc: '2.0',
    id: 'cli-free-show',
    method: 'tools/call',
    params: {name: 'memory_show', arguments: {id: memoryId}},
  });
  assert.equal(show?.result?.isError, false, 'MCP memory_show returned isError');
  const text = show?.result?.content?.[0]?.text;
  assert.equal(typeof text, 'string', 'MCP memory_show missing text content');
  const envelope = JSON.parse(text);
  assert.equal(envelope.command, 'show');
  assert.equal(envelope.status, 'ok');
  assert.equal(envelope.details?.entry?.id, memoryId);
}

export async function verifyCliFreePlugins({root, env: runtimeEnv}) {
  const dataDir = runtimeEnv?.RSRS_DATA_DIR ?? join(root, 'profile');
  const binDir = runtimeEnv?.RSRS_BIN_DIR ?? join(root, 'bin');
  // Isolate environment with empty PATH and no rsrs binary in bin/ or profile/bin/.
  const env = {PATH: '', RSRS_DATA_DIR: dataDir};
  assert.equal(env.PATH, '');
  await assertAbsent(join(binDir, 'rsrs'));
  await assertAbsent(join(binDir, 'rsrs.exe'));
  await assertAbsent(join(dataDir, 'bin', 'rsrs'));
  await assertAbsent(join(dataDir, 'bin', 'rsrs.exe'));

  const client = new RuntimeClient({env, mainDataDir: dataDir});
  const health = await client.health();
  assert.ok(health.capabilities?.includes('openapi.v1'), 'Missing openapi.v1 capability');
  assert.ok(
    health.capabilities?.includes('memories.v1.extended'),
    'Missing memories.v1.extended capability',
  );

  const secretSample = 'api_key: sk-1234567890abcdef1234';
  assert.equal(containsSecret(secretSample), true);
  await assert.rejects(
    () => client.write({content: secretSample}),
    err => err instanceof RuntimeError && err.code === 'contains_secret',
  );

  const candidates = await client.candidates({content: 'CLI-free candidate probe'});
  assert.ok(Array.isArray(candidates.merge) && Array.isArray(candidates.parent));

  const memA = await client.write({
    content: 'CLI-free decision memory',
    title: 'Decision note',
    category: 'decision',
    project: 'cli-free-e2e',
    operation_id: 'cli-free-op-a',
  });
  assert.equal(typeof memA?.id, 'string');
  assert.ok(memA.id.length >= 8);
  assert.equal(memA.category, 'decision');

  const receipt = await client.receipt('cli-free-op-a');
  assert.equal(receipt?.operation_id, 'cli-free-op-a');
  assert.equal(receipt?.memory_id, memA.id);

  const resolved = await client.resolve(memA.id.slice(0, 8));
  assert.equal(resolved?.id, memA.id);

  const memB = await client.write({
    content: 'CLI-free related memory',
    title: 'Related note',
    project: 'cli-free-e2e',
    see_also: [memA.id],
    operation_id: 'cli-free-op-b',
  });
  assert.equal(typeof memB?.id, 'string');
  assert.ok(memB.id.length > 0);

  const memMerged = await client.request('POST', '/v1/memories/merge', {
    ids: [memA.id, memB.id],
    content: 'CLI-free merged memory',
    title: 'Merged note',
    project: 'cli-free-e2e',
    operation_id: 'cli-free-op-merge',
  });
  assert.equal(typeof memMerged?.id, 'string');
  assert.ok(memMerged.id.length > 0);

  await callMcpShow(client, memMerged.id);
}
