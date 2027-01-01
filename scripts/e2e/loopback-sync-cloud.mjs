import assert from 'node:assert/strict';
import {randomBytes, randomUUID} from 'node:crypto';
import {createServer} from 'node:http';
import {once} from 'node:events';

// Disposable ciphertext store. No decryption keys or production services are used.
export async function startLoopbackSyncCloud({v2Enabled = true, canaries = []} = {}) {
  const secrets = new Set(canaries);
  const accounts = new Map(), tokens = new Map(), salts = new Map();
  const stats = {pushRequests: [], snifferViolations: [], requests: [], receipts: [], resolutions: []};
  const wireFields = new Set(['id', 'ciphertext', 'nonce', 'embedding_enc', 'updated_at', 'deleted', 'user',
    'op_id', 'base_rev', 'parent_op_id', 'blob', 'epoch', 'items']);
  const fail = (status, message) => { throw Object.assign(new Error(message), {status}); };
  function sniff(path, body) {
    stats.pushRequests.push({path, body: structuredClone(body)});
    const wire = JSON.stringify(body);
    const forbidden = [...secrets, '"local_plain"', '"payload_json"', '"source_token"', '"content":', '"title":'];
    const violations = [];
    if (forbidden.some(word => wire.includes(word))) violations.push('plaintext in push JSON');
    function visit(value) {
      if (!value || typeof value !== 'object') return;
      if (Array.isArray(value)) { for (const child of value) visit(child); return; }
      if (Object.keys(value).some(key => !wireFields.has(key))) violations.push('non-wire field in push JSON');
      if (Object.hasOwn(value, 'id') && (Object.hasOwn(value, 'updated_at') ||
          Object.hasOwn(value, 'ciphertext') || Object.hasOwn(value, 'nonce'))) {
        if (!value.deleted && !value.purged &&
            (typeof value.ciphertext !== 'string' || !value.ciphertext.trim() ||
             typeof value.nonce !== 'string' || !value.nonce.trim())) violations.push('unsealed live blob');
      }
      for (const child of Object.values(value)) visit(child);
    }
    visit(body);
    stats.snifferViolations.push(...violations.map(reason => ({path, reason})));
    if (violations.length) fail(422, 'wire security sniffer rejected push');
  }
  function append(account, blob, status, op_id = null) {
    const event = {rev: ++account.rev, status, op_id, blob: {...blob, user: account.user}};
    account.changes.push(event);
    if (status === 'applied') account.heads.set(blob.id, event);
    return event;
  }
  function counts(account) {
    return {total: account.heads.size, alive: [...account.heads.values()].filter(x => !x.blob.deleted).length};
  }
  function pushV1(account, blob) {
    if (!blob || typeof blob.id !== 'string' || !blob.updated_at) fail(400, 'invalid blob');
    const previous = account.heads.get(blob.id);
    const replaced = !previous || blob.updated_at > previous.blob.updated_at;
    if (previous && JSON.stringify(previous.blob) === JSON.stringify({...blob, user: account.user})) return false;
    append(account, blob, replaced ? 'applied' : 'legacy_rejected');
    return replaced;
  }
  function pushV2(account, operation) {
    const {op_id, base_rev, parent_op_id, blob} = operation;
    if (!op_id || !blob?.id || !blob.updated_at) fail(400, 'invalid operation');
    const prior = account.operations.get(op_id);
    if (prior) {
      if (prior.wire !== JSON.stringify(operation)) fail(409, 'operation identity reused');
      return {...prior.receipt, status: 'duplicate'};
    }
    const head = account.heads.get(blob.id);
    const parent = parent_op_id && account.operations.get(parent_op_id)?.receipt;
    const expected = parent?.status === 'applied' ? parent.stored_rev : (base_rev ?? 0);
    const status = expected === (head?.rev ?? 0) && (!head || blob.updated_at > head.blob.updated_at)
      ? 'applied' : 'conflict_saved';
    const event = append(account, blob, status, op_id);
    const receipt = {op_id, status, stored_rev: event.rev, head_rev: account.heads.get(blob.id)?.rev ?? 0};
    account.operations.set(op_id, {wire: JSON.stringify(operation), receipt});
    stats.receipts.push(receipt);
    return receipt;
  }
  function epoch(account, body) {
    if (body.epoch !== account.epoch) fail(409, 'sync epoch mismatch');
  }
  function page(items, after, until, key) {
    const selected = items.filter(item => item[key] > after && item[key] <= until).slice(0, 200);
    const cursor = selected.at(-1)?.[key] ?? until;
    return {cursor, until, has_more: items.some(item => item[key] > cursor && item[key] <= until), selected};
  }
  const server = createServer(async (request, response) => {
    const reply = (status, value) => {
      response.writeHead(status, {'content-type': 'application/json', connection: 'close'});
      response.end(JSON.stringify(value));
    };
    try {
      const url = new URL(request.url, 'http://127.0.0.1');
      const path = url.pathname, method = request.method;
      stats.requests.push({method, path});
      let raw = '';
      for await (const chunk of request) {
        raw += chunk;
        if (raw.length > 4 * 1024 * 1024) fail(413, 'request too large');
      }
      let body;
      try { body = raw ? JSON.parse(raw) : {}; } catch { fail(400, 'invalid JSON'); }
      if (method === 'POST' && ['/push', '/push/batch', '/v2/push/batch', '/forget'].includes(path)) sniff(path, body);
      if (method === 'GET' && path === '/auth/salt') {
        const user = url.searchParams.get('user');
        if (!user) fail(400, 'user required');
        if (!salts.has(user)) salts.set(user, randomBytes(16).toString('hex'));
        return reply(200, {salt: salts.get(user)});
      }
      if (method === 'POST' && ['/register', '/login'].includes(path)) {
        const {user, pass_hash} = body;
        if (!user || !pass_hash) fail(400, 'credentials required');
        let account = accounts.get(user);
        if (path === '/register') {
          if (account) fail(409, 'already registered');
          account = {user, pass_hash, vault: null, epoch: randomUUID(), rev: 0, seq: 0,
            heads: new Map(), operations: new Map(), changes: [], resolutions: []};
          accounts.set(user, account);
          salts.set(user, body.salt ?? salts.get(user) ?? randomBytes(16).toString('hex'));
        } else if (!account || account.pass_hash !== pass_hash) fail(401, 'invalid credentials');
        const token = randomUUID();
        tokens.set(token, account);
        return reply(200, {token, session_id: randomUUID()});
      }
      const account = tokens.get(request.headers.authorization?.replace(/^Bearer /, ''));
      if (!account) fail(401, 'test account bearer required');
      if (path === '/api/self/vault') {
        if (method === 'GET') return account.vault ? reply(200, account.vault) : reply(404, {error: 'no vault'});
        if (method === 'POST') {
          account.vault = structuredClone(body);
          return reply(200, {ok: true});
        }
      }
      if (method === 'GET' && path === '/count') return reply(200, {count: counts(account).alive});
      if (method === 'GET' && path === '/sync/capabilities') {
        if (!v2Enabled) fail(404, 'v2 disabled; use legacy sync');
        return reply(200, {protocols: [1, 2], epoch: account.epoch, push_items: 100,
          push_bytes: 1024 * 1024, conflict_resolution: true});
      }
      if (path.startsWith('/v2/')) {
        if (!v2Enabled) fail(404, 'v2 disabled');
        epoch(account, method === 'GET' ? Object.fromEntries(url.searchParams) : body);
      }
      if (method === 'POST' && path === '/v2/push/batch') {
        if (!Array.isArray(body.items)) fail(400, 'items required');
        return reply(200, {results: body.items.map(item => pushV2(account, item))});
      }
      if (method === 'GET' && ['/v2/snapshot', '/v2/pull'].includes(path)) {
        const after = Number(url.searchParams.get('after') ?? 0);
        const until = Number(url.searchParams.get('until') ?? account.rev);
        const items = path === '/v2/snapshot' ? [...account.heads.values()].sort((a, b) => a.rev - b.rev) : account.changes;
        const {selected, ...paging} = page(items, after, until, 'rev');
        return reply(200, {epoch: account.epoch, ...paging, ...counts(account), changes: selected});
      }
      if (method === 'POST' && path === '/v2/conflicts/resolve') {
        const results = body.items.map(decision => {
          const {conflict_rev, expected_head_rev, action, restore_op_id = null} = decision;
          const prior = account.resolutions.find(item => item.conflict_rev === conflict_rev);
          if (prior) return {conflict_rev, outcome: 'processed', resolution: prior};
          const conflict = account.changes.find(item => item.rev === conflict_rev && item.status !== 'applied');
          if (!conflict) return {conflict_rev, outcome: 'stale', resolution: null};
          const head_rev = account.heads.get(conflict.blob.id)?.rev ?? 0;
          if (!['equivalent', 'keep_current', 'take_incoming', 'merge', 'restore'].includes(action)) fail(400, 'invalid resolution action');
          if (['equivalent', 'keep_current'].includes(action) ? expected_head_rev !== head_rev :
              account.operations.get(restore_op_id)?.receipt.stored_rev !== head_rev ||
              account.operations.get(restore_op_id)?.receipt.status !== 'applied') {
            return {conflict_rev, outcome: 'stale', resolution: null};
          }
          const resolution = {seq: ++account.seq, conflict_rev, id: conflict.blob.id, action,
            head_rev, restore_op_id, processed_at: new Date().toISOString()};
          account.resolutions.push(resolution);
          stats.resolutions.push(resolution);
          return {conflict_rev, outcome: 'processed', resolution};
        });
        return reply(200, {results});
      }
      if (method === 'GET' && path === '/v2/conflicts/resolutions') {
        const {selected, ...paging} = page(account.resolutions, Number(url.searchParams.get('after') ?? 0),
          Number(url.searchParams.get('until') ?? account.seq), 'seq');
        return reply(200, {epoch: account.epoch, ...paging, resolutions: selected});
      }
      if (method === 'POST' && path === '/push/batch') return reply(200, {replaced: body.items.map(blob => pushV1(account, blob))});
      if (method === 'POST' && path === '/push') return reply(200, {replaced: pushV1(account, body)});
      if (method === 'POST' && path === '/forget') {
        const previous = account.heads.get(body.id);
        if (previous) append(account, {...previous.blob, deleted: true, updated_at: new Date().toISOString()}, 'applied');
        return reply(200, {deleted: Boolean(previous)});
      }
      if (method === 'GET' && path === '/pull') {
        const since = Number(url.searchParams.get('since') ?? 0);
        return reply(200, {blobs: [...account.heads.values()].filter(x => x.rev > since).map(x => x.blob),
          cursor: account.rev, ...counts(account)});
      }
      if (method === 'GET' && path === '/max') return reply(200, {
        max: [...account.heads.values()].map(x => x.blob.updated_at).sort().at(-1) ?? null,
      });
      fail(404, 'unknown loopback cloud route');
    } catch (error) {
      reply(error.status ?? 500, {error: error.status ? error.message : 'loopback cloud internal failure'});
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {
    url: `http://127.0.0.1:${server.address().port}`, stats,
    registerCanary(value) { assert.equal(typeof value, 'string'); assert(value.length); secrets.add(value); },
    resetSniffer() { stats.pushRequests.length = 0; stats.snifferViolations.length = 0; },
    close: () => new Promise((resolve, reject) => {
      server.close(error => error ? reject(error) : resolve());
      server.closeAllConnections();
    }),
  };
}
