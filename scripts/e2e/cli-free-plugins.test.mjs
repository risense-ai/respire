import assert from 'node:assert/strict';
import {mkdtemp, mkdir, rm, writeFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {verifyCliFreePlugins} from './cli-free-plugins.mjs';

test('verifyCliFreePlugins exercises RuntimeClient and HTTP /mcp without any rsrs binary', async () => {
  const root = await mkdtemp(join(tmpdir(), 'respire-cli-free-'));
  const dataDir = join(root, 'profile');
  await mkdir(join(dataDir, 'runtime'), {recursive: true});

  let writeCalls = 0;
  let mergeCalls = 0;
  const server = createServer((req, res) => {
    const chunks = [];
    req.on('data', c => chunks.push(c));
    req.on('end', () => {
      const url = new URL(req.url, 'http://127.0.0.1');
      const raw = Buffer.concat(chunks).toString('utf8');
      const body = raw ? JSON.parse(raw) : null;
      const send = (status, data) => {
        res.writeHead(status, {'content-type': 'application/json'});
        res.end(JSON.stringify(data));
      };

      if (url.pathname === '/v1/health') {
        return send(200, {
          status: 'ready',
          account_id: 'acc-1',
          instance_id: 'inst-1',
          generation: 1,
          capabilities: ['openapi.v1', 'memories.v1.extended', 'auth.handshake.v1'],
        });
      }
      if (req.method === 'POST' && url.pathname === '/v1/auth/handshake') {
        const proof = req.headers['x-respire-handshake-proof'];
        assert.ok(typeof proof === 'string' && proof.startsWith('rhp1_'));
        assert.deepEqual(body, {scopes: ['query-log:read']});
        return send(200, {
          access_token: 'owner-lease-tok',
          token_type: 'Bearer',
          expires_in: 300,
          scopes: ['query-log:read'],
        });
      }
      if (req.method === 'GET' && url.pathname === '/v1/query-log') {
        assert.equal(req.headers.authorization, 'Bearer owner-lease-tok');
        return send(200, {items: [], stats: {total: 1}});
      }
      if (req.headers.authorization !== 'Bearer cli-free-token') {
        return send(401, {title: 'unauthorized'});
      }
      if (req.method === 'POST' && url.pathname === '/v1/memories/candidates') {
        assert.equal(body.content, 'CLI-free candidate probe');
        return send(200, {merge: [], parent: []});
      }
      if (req.method === 'POST' && url.pathname === '/v1/memories') {
        writeCalls++;
        if (writeCalls === 1) {
          assert.equal(body.category, 'decision');
          assert.equal(body.project, 'cli-free-e2e');
          return send(201, {id: 'mem-a1234567', category: 'decision', content: body.content});
        }
        if (writeCalls === 2) {
          assert.equal(body.project, 'cli-free-e2e');
          assert.deepEqual(body.see_also, ['mem-a1234567']);
          return send(201, {id: 'mem-b1234567', project: 'cli-free-e2e', content: body.content});
        }
        assert.equal(body.operation_id, 'cli-free-py-op');
        assert.equal(body.category, 'decision');
        return send(201, {id: 'mem-py123456', category: 'decision', content: body.content});
      }
      if (req.method === 'GET' && url.pathname === '/v1/memories/receipts/cli-free-op-a') {
        return send(200, {operation_id: 'cli-free-op-a', memory_id: 'mem-a1234567', outcome: 'committed'});
      }
      if (req.method === 'GET' && url.pathname === '/v1/memories/receipts/cli-free-py-op') {
        return send(200, {operation_id: 'cli-free-py-op', memory_id: 'mem-py123456', outcome: 'committed'});
      }
      if (req.method === 'GET' && url.pathname === '/v1/memories/resolve') {
        const prefix = url.searchParams.get('prefix');
        if (prefix === 'mem-a123') return send(200, {id: 'mem-a1234567'});
        assert.equal(prefix, 'mem-py12');
        return send(200, {id: 'mem-py123456'});
      }
      if (req.method === 'POST' && url.pathname === '/v1/diary') {
        assert.equal(body.date, '2026-12-13');
        assert.ok(body.content.includes('Magpie'));
        return send(200, {id: 'diary-1', date: '2026-12-13', content: body.content});
      }
      if (req.method === 'GET' && url.pathname === '/v1/diary/search') {
        assert.equal(url.searchParams.get('query'), 'Magpie');
        assert.equal(url.searchParams.get('mode'), 'lexical');
        return send(200, {
          items: [{source_id: 'diary-1', fragment_id: 'frag-1', text: 'Magpie diary token entry'}],
          semantic_ready: false,
          pending_fragments: 0,
          truncated: false,
          max_chars: 4000,
          offset_unit: 'unicode_scalar',
        });
      }
      if (req.method === 'GET' && url.pathname === '/v1/diary/fragment') {
        assert.equal(url.searchParams.get('source_id'), 'diary-1');
        assert.equal(url.searchParams.get('fragment_id'), 'frag-1');
        return send(200, {
          items: [{source_id: 'diary-1', fragment_id: 'frag-1', text: 'Magpie diary token entry'}],
          semantic_ready: false,
          pending_fragments: 0,
          truncated: false,
          max_chars: 4000,
          offset_unit: 'unicode_scalar',
        });
      }
      if (req.method === 'POST' && url.pathname === '/v1/memories/recall') {
        assert.equal(body.query, 'CLI-free merged memory');
        assert.equal(body.top_k, 10);
        assert.equal(body.mode, undefined);
        if (body.project === 'cli-free-e2e') {
          return send(200, {
            hits: [{score: 0.95, memory: {id: 'mem-merged-99', project: 'cli-free-e2e', content: 'CLI-free merged memory'}}],
            related: [],
            request_id: 'req-recall-hit',
          });
        }
        return send(200, {hits: [], related: [], request_id: 'req-recall-miss'});
      }
      if (req.method === 'DELETE' && url.pathname.startsWith('/v1/memories/')) {
        assert.equal(raw, '');
        return send(204);
      }
      if (req.method === 'POST' && url.pathname === '/v1/memories/merge') {
        mergeCalls++;
        assert.equal(body.project, 'cli-free-e2e');
        assert.deepEqual(body.ids, ['mem-a1234567', 'mem-b1234567']);
        return send(201, {id: 'mem-merged-99', project: 'cli-free-e2e', content: body.content});
      }
      if (req.method === 'POST' && url.pathname === '/mcp') {
        if (body.method === 'initialize') {
          return send(200, {jsonrpc: '2.0', id: body.id, result: {capabilities: {tools: {}}}});
        }
        if (body.method === 'tools/list') {
          return send(200, {jsonrpc: '2.0', id: body.id, result: {tools: [{name: 'memory_show'}]}});
        }
        if (body.method === 'tools/call') {
          assert.equal(body.params.name, 'memory_show');
          assert.equal(body.params.arguments.id, 'mem-merged-99');
          return send(200, {
            jsonrpc: '2.0',
            id: body.id,
            result: {
              isError: false,
              content: [{type: 'text', text: JSON.stringify({command: 'show', status: 'ok', details: {entry: {id: 'mem-merged-99'}}})}],
            },
          });
        }
      }
      send(404, {title: 'not_found'});
    });
  });

  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  try {
    const {port} = server.address();
    await writeFile(join(dataDir, 'runtime', 'token'), 'cli-free-token');
    const ownerDir = join(dataDir, 'runtime', '.owner-credentials-inst-1');
    await mkdir(ownerDir, {recursive: true, mode: 0o700});
    await writeFile(join(ownerDir, 'secret'), Buffer.alloc(48, 7), {mode: 0o600});
    await writeFile(
      join(dataDir, 'runtime', 'endpoint.json'),
      JSON.stringify({url: `http://127.0.0.1:${port}`, instance_id: 'inst-1'}),
    );
    await verifyCliFreePlugins({
      root,
      env: {RSRS_DATA_DIR: dataDir, RSRS_BIN_DIR: join(root, 'bin')},
    });
    assert.equal(writeCalls, 3, 'contains_secret write must be rejected client-side');
    assert.equal(mergeCalls, 1);
  } finally {
    server.close();
    await rm(root, {recursive: true, force: true});
  }
});
