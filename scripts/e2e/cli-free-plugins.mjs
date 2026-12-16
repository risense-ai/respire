import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {access, readFile} from 'node:fs/promises';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import {
  RuntimeClient,
  RuntimeError,
  containsSecret,
} from '../../packages/plugin-runtime-clients/js/respire-runtime-client.mjs';

const execFileAsync = promisify(execFile);
const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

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

  // Verify project-filtered recall hit and miss without CLI.
  const hitRecall = await client.recall({
    query: 'CLI-free merged memory',
    project: 'cli-free-e2e',
    top_k: 10,
  });
  assert.ok(
    Array.isArray(hitRecall?.hits) && hitRecall.hits.some(hit => hit.memory?.id === memMerged.id),
    'Expected project-filtered recall to return merged memory',
  );
  const missRecall = await client.recall({
    query: 'CLI-free merged memory',
    project: 'cli-free-other',
    top_k: 10,
  });
  assert.ok(
    Array.isArray(missRecall?.hits) && !missRecall.hits.some(hit => hit.memory?.id === memMerged.id),
    'Expected mismatched project recall to exclude cli-free-e2e memory',
  );

  // Verify local owner handshake + /v1/query-log when available, or fail closed with owner_unavailable.
  try {
    const qlog = await client.queryLog();
    assert.ok(Array.isArray(qlog?.items), 'Expected query-log items array');
    assert.equal(typeof qlog?.stats?.total, 'number');
  } catch (err) {
    assert.ok(
      !health.capabilities?.includes('auth.handshake.v1') &&
        err instanceof RuntimeError &&
        err.code === 'owner_unavailable',
      `Unexpected queryLog failure: ${err}`,
    );
  }

  // Verify Magpie diary write, lexical search, and fragment read without CLI.
  const diary = await client.request('POST', '/v1/diary', {
    date: '2026-12-13',
    content: 'Magpie diary token entry',
  });
  assert.equal(typeof diary?.id, 'string');
  const search = await client.request('GET', '/v1/diary/search?query=Magpie&mode=lexical');
  assert.ok(Array.isArray(search?.items) && search.items.length >= 1, 'Expected lexical diary fragment');
  const hit = search.items[0];
  assert.equal(typeof hit?.source_id, 'string');
  assert.equal(typeof hit?.fragment_id, 'string');
  const frag = await client.request(
    'GET',
    `/v1/diary/fragment?source_id=${encodeURIComponent(hit.source_id)}&fragment_id=${encodeURIComponent(hit.fragment_id)}`,
  );
  assert.ok(Array.isArray(frag?.items) && frag.items.length >= 1);
  assert.ok(frag.items.some(item => typeof item.text === 'string' && item.text.includes('Magpie')));

  // Verify DELETE /v1/memories/{id} succeeds without injecting a request body.
  const deleted = await client.request('DELETE', `/v1/memories/${encodeURIComponent(memMerged.id)}`);
  assert.equal(deleted, null);
  await assert.rejects(
    () => client.request('GET', `/v1/memories/${encodeURIComponent(memMerged.id)}`),
    err => err instanceof RuntimeError && err.status === 404,
  );

  // Verify Python respire_runtime.py client works with empty PATH and no rsrs binary.
  await verifyPythonClient(dataDir);

  // Guard embedded inject templates against legacy CLI command regressions.
  await verifyInjectTemplatesCliFree();
}

async function verifyInjectTemplatesCliFree() {
  const templates = [
    {rel: 'apps/cli/docs/i18n/respire.md', requireMcp: true},
    {rel: 'apps/cli/docs/i18n/respire-lite.md', requireMcp: true},
    {rel: 'apps/cli/docs/respire-readonly.md', requireMcp: true},
    {rel: 'apps/cli/docs/respire-off.md', requireMcp: false},
  ];
  const cliCommandPattern = /\brsrs\s+--client-only\s+(?:--json\b|[a-z][a-z0-9-]*\b)/;
  for (const {rel, requireMcp} of templates) {
    const content = await readFile(join(REPO_ROOT, rel), 'utf8');
    assert.ok(content.length > 0, `Template ${rel} must not be empty`);
    assert.equal(
      cliCommandPattern.test(content),
      false,
      `Template ${rel} must not instruct legacy rsrs --client-only CLI commands`,
    );
    if (requireMcp) {
      assert.ok(
        content.includes('Respire Runtime MCP'),
        `Template ${rel} must reference Respire Runtime MCP`,
      );
    }
  }
}

async function resolvePythonExecutable() {
  const candidates = [];
  if (process.env.PYTHON_BIN) candidates.push([process.env.PYTHON_BIN, []]);
  candidates.push(['python3', []], ['python', []]);
  if (process.platform === 'win32') candidates.push(['py', ['-3']]);
  for (const [cmd, prefix] of candidates) {
    try {
      const {stdout} = await execFileAsync(
        cmd,
        [...prefix, '-c', 'import sys; print(sys.executable)'],
        {windowsHide: true, timeout: 10_000},
      );
      const exe = stdout.trim();
      if (exe) return exe;
    } catch {
      // Try next candidate; Windows Store stubs exit non-zero here.
    }
  }
  throw new Error('No working Python 3 interpreter found for CLI-free E2E');
}

async function verifyPythonClient(dataDir) {
  const pythonExe = await resolvePythonExecutable();
  const pyEnv = {
    PATH: '',
    RSRS_DATA_DIR: dataDir,
    PYTHONPATH: join(REPO_ROOT, 'packages', 'plugin-runtime-clients', 'py'),
  };
  if (process.platform === 'win32') {
    if (process.env.SystemRoot) pyEnv.SystemRoot = process.env.SystemRoot;
    if (process.env.WINDIR) pyEnv.WINDIR = process.env.WINDIR;
  }
  const pyScript = [
    'import os',
    'from respire_runtime import RuntimeClient, contains_secret',
    'assert os.environ.get("PATH", "") == ""',
    'assert contains_secret("api_key: sk-1234567890abcdef1234") is True',
    'client = RuntimeClient(env=dict(os.environ), main_data_dir=os.environ["RSRS_DATA_DIR"])',
    'health = client.health()',
    'assert "openapi.v1" in health.get("capabilities", [])',
    'mem = client.write({"content": "CLI-free Python memory", "title": "Py note", "category": "decision", "project": "cli-free-e2e", "operation_id": "cli-free-py-op"})',
    'assert isinstance(mem.get("id"), str) and len(mem["id"]) >= 8',
    'rec = client.receipt("cli-free-py-op")',
    'assert rec.get("operation_id") == "cli-free-py-op" and rec.get("memory_id") == mem["id"]',
    'res = client.resolve(mem["id"][:8])',
    'assert res.get("id") == mem["id"]',
    'assert client.request("DELETE", f"/v1/memories/{mem[\'id\']}") is None',
  ].join('\n');
  await execFileAsync(pythonExe, ['-c', pyScript], {
    env: pyEnv,
    windowsHide: true,
    timeout: 30_000,
  });
}
