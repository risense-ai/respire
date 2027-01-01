import assert from 'node:assert/strict';
import {createCipheriv, createHash, hkdfSync, randomBytes, randomUUID} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readFile, readdir, realpath, rm, stat, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {setTimeout as delay} from 'node:timers/promises';
import {assertBinary, httpTarget, isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../test-cases/targets.mjs';
import {prepareModernReady, unlockModernReady} from '../../test-cases/modern-ready.mjs';
import {startLoopbackSyncCloud} from './loopback-sync-cloud.mjs';
import {prepareRecall} from './switch-fixture.mjs';

const [newRuntimeBin, oldRuntimeBin, cliBin] = process.argv.slice(2).map(path => resolve(path));
const summary = [], tail = 'blind-tail-' + randomUUID();
const longBody = '\u8bb0\u5fc6\u540c\u6b65\u9a8c\u8bc1'.repeat(180) + ' ' + tail;
const redact = text => String(text).replace(/A3-[\da-f-]+/gi, '[recovery-code]').replace(/Bearer \S+/gi, 'Bearer [redacted]');

async function poll(check, label, timeout = 30_000) {
  const deadline = Date.now() + timeout;
  do {
    const value = await check();
    if (value) return value;
    await delay(50);
  } while (Date.now() < deadline);
  throw new Error('Timed out: ' + label);
}
async function http(base, path, {method = 'GET', body, token, status = 200, headers = {}} = {}) {
  const response = await fetch(base + path, {method, redirect: 'error', signal: AbortSignal.timeout(30_000),
    headers: {connection: 'close', accept: 'application/json', ...(token && {authorization: `Bearer ${token}`}),
      ...(body !== undefined && {'content-type': 'application/json'}), ...headers},
    body: body === undefined ? undefined : JSON.stringify(body)});
  const text = await response.text();
  assert.equal(response.status, status, `${method} ${path}: ${redact(text).slice(0, 700)}`);
  return text ? JSON.parse(text) : undefined;
}
const api = (device, path, options = {}) => http(device.base, path, {token: device.token, ...options});
const list = device => api(device, '/v1/memories?limit=100');
const show = (device, id, status = 200) => api(device, `/v1/memories/${id}`, {status});
const patch = (device, id, content) => api(device, `/v1/memories/${id}`, {method: 'PATCH', body: {content}});
async function remember(device, content, fields = {}) {
  device.cloud?.registerCanary(content);
  return api(device, '/v1/memories', {method: 'POST', status: 201,
    body: {content, title: content.slice(0, 35), ...fields}});
}
function sqlite(device, action) {
  const db = new DatabaseSync(join(device.env.RSRS_DATA_DIR, 'rsrs.db'), {readOnly: true});
  try { return action(db); } finally { db.close(); }
}
function plaintext(device, entries) {
  sqlite(device, db => {
    assert.equal(db.prepare('PRAGMA user_version').get().user_version, 2);
    for (const entry of entries) {
      const row = db.prepare('SELECT content FROM memories WHERE id=?').get(entry.id);
      assert.equal(row?.content, entry.content, 'Full SQLite plaintext body');
    }
    const {pending_unmigrated} = db.prepare("SELECT count(*) AS pending_unmigrated FROM memories WHERE ciphertext<>'' AND source_token='' AND purged=0").get();
    assert.equal(pending_unmigrated, 0);
    const {uncompacted} = db.prepare("SELECT count(*) AS uncompacted FROM memories WHERE (source_token<>'' OR purged<>0) AND (ciphertext<>'' OR nonce<>'' OR embedding_enc<>'' OR embedding IS NOT NULL OR length(source_token)>67 OR (source_token<>'' AND substr(source_token,1,3)<>'v2:'))").get();
    assert.equal(uncompacted, 0, 'Migrated/plaintext rows must have scrubbed legacy columns and compact v2 source_token');
  });
}
function binding(device) {
  const row = sqlite(device, db => db.prepare("SELECT value FROM meta WHERE key='sync_binding_v1'").get());
  assert(row, 'sync_binding_v1 must be stamped');
  const bound = JSON.parse(row.value);
  assert.equal(bound.addr, device.cloud.url);
  assert(bound.user && bound.urk_fingerprint);
}
async function command(device, args, {host = false, binary = cliBin} = {}) {
  const child = ownedProcess(binary, [...(host ? [] : ['--client-only']), '--json', ...args],
    {cwd: device.root, env: device.env, stdio: ['ignore', 'pipe', 'pipe'], signal: AbortSignal.timeout(90_000)});
  let stdout = '', stderr = '';
  child.child.stdout.setEncoding('utf8').on('data', chunk => { stdout += chunk; });
  child.child.stderr.setEncoding('utf8').on('data', chunk => { stderr += chunk; });
  return withCleanup(async () => {
    const result = await child.closed;
    assert.equal(result.code, 0, `CLI ${args[0]}: ${redact(stderr).slice(-700)}`);
    const envelope = JSON.parse(stdout);
    assert(['ok', 'warn'].includes(envelope.status), `CLI ${args[0]} returned ${envelope.status}`);
    return envelope;
  }, () => child.stop());
}
async function sync(device) {
  const accepted = await api(device, '/v1/sync/trigger', {method: 'POST', body: {}, status: 202});
  assert(accepted.operation_id);
  await poll(async () => {
    const job = await api(device, '/v1/operations/' + accepted.operation_id);
    assert(!['failed', 'cancelled'].includes(job.state), 'Sync must succeed first try: ' + JSON.stringify(job));
    return job.state === 'completed';
  }, 'sync completion');
  assert.deepEqual(device.cloud.stats.snifferViolations, [], 'Push leaked plaintext or unsealed blobs');
}
async function recall(device, query) {
  return poll(async () => {
    try { return await api(device, '/v1/memories/recall', {method: 'POST', body: {query, top_k: 10, related: false}}); }
    catch (error) { if (!error.message.includes('index_pending')) throw error; }
  }, 'recall index');
}
async function mcp(device, method, params = {}) {
  const result = await api(device, '/mcp', {method: 'POST', body: {jsonrpc: '2.0', id: randomUUID(), method, params}});
  assert(!result.error, JSON.stringify(result.error));
  assert(!result.result?.isError, JSON.stringify(result.result));
  assert(result.result);
  return result.result;
}
async function tool(device, name, args = {}) {
  const result = await mcp(device, 'tools/call', {name, arguments: args});
  const envelope = JSON.parse(result.content.find(item => item.type === 'text').text);
  assert(['ok', 'warn'].includes(envelope.status), 'MCP business command failed: ' + name);
  return envelope;
}
async function account(cloud) {
  const user = 'local';
  const {salt} = await http(cloud.url, '/auth/salt?user=' + user);
  const registered = await http(cloud.url, '/register', {method: 'POST', body: {user, salt, pass_hash: randomUUID()}});
  return {user, addr: cloud.url, ...registered};
}
async function device(ctx, binary, {cloud, shared, keyless = false} = {}) {
  const root = await mkdtemp(join(ctx.root, 'device-')), port = await loopbackPort(), token = 'e2e-' + randomUUID();
  const env = {...isolatedEnv(root, port, token), RSRS_CORE_TEST_MODE: '1', RSRS_NO_AUTOSYNC: '1',
    RSRS_MCP_ALLOW: 'memory_remember,memory_show,memory_recall,memory_list,memory_status', RSRS_UPDATE_CHECK: '0'};
  await mkdir(env.RSRS_DATA_DIR, {mode: 0o700});
  let fixture;
  if (!keyless) {
    fixture = await prepareModernReady(root, env, token, {deviceLocal: true});
    let session = JSON.parse(await readFile(join(env.RSRS_DATA_DIR, 'session.json'), 'utf8'));
    if (shared) { session = shared.session; fixture.superPassword = shared.fixture.superPassword; }
    else if (cloud) session = {...session, ...await account(cloud)};
    const bytes = JSON.stringify(session);
    await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), bytes, {mode: 0o600});
    fixture.sessionSha256 = createHash('sha256').update(bytes).digest('hex');
    if (cloud && !shared) await http(cloud.url, '/api/self/vault', {method: 'POST', token: session.token,
      body: {version: 4, kdf_salt: session.kdf_salt, wrapped_urk: session.wrapped_urk, urk_nonce: session.urk_nonce}});
    shared = {session, fixture};
  } else {
    // Apply the existing owner-only Windows fixture ACL, then remove its disposable session before boot.
    await prepareModernReady(root, env, token, {deviceLocal: true});
    await rm(join(env.RSRS_DATA_DIR, 'session.json'));
  }
  const d = {root, env, token, cloud, fixture, shared, base: `http://127.0.0.1:${port}`, binary};
  ctx.devices.push(d);
  await start(d, binary);
  d.target = httpTarget(d.base, {authorization: `Bearer ${d.token}`});
  await prepareRecall(d);
  return d;
}
async function start(d, binary) {
  await rm(join(d.env.RSRS_DATA_DIR, 'runtime', 'endpoint.json'), {force: true});
  d.runtime = ownedProcess(binary, ['serve', '--host', '127.0.0.1', '--port', d.env.RSRS_RPC_PORT,
    '--data-dir', d.env.RSRS_DATA_DIR], {cwd: d.root, env: d.env, stdio: ['ignore', 'pipe', 'pipe']});
  d.logs = '';
  for (const stream of [d.runtime.child.stdout, d.runtime.child.stderr]) {
    stream.setEncoding('utf8').on('data', chunk => { d.logs = (d.logs + chunk).slice(-16000); });
  }
  if (d.fixture) await unlockModernReady(d.base, d.runtime.child.pid, d.env.RSRS_DATA_DIR, d.fixture, d.token,
    () => d.runtime.assertRunning());
  await poll(async () => {
    d.runtime.assertRunning();
    try {
      const health = await api(d, '/api/health');
      assert.equal(health.pid, d.runtime.child.pid);
      return health.state === 'ready' && health.store_ready === true;
    } catch (error) { if (error.cause?.code !== 'ECONNREFUSED' && !error.message.includes('runtime_starting')) throw error; }
  }, 'owned ready Runtime');
  assert.equal((await api(d, '/v1/health')).status, 'ready');
}
async function stage(name, run) {
  const started = Date.now(), ctx = {root: await mkdtemp(join(await realpath(tmpdir()), 'respire-blind-')), devices: [], clouds: [], guards: []};
  let failure;
  console.log('RUN ' + name);
  try { await run(ctx); } catch (error) { failure = error; }
  for (const d of ctx.devices.reverse()) {
    try {
      if (d.managed) await command(d, ['runtime', 'stop'], {host: true});
      await d.runtime?.stop();
    } catch (error) { failure ??= error; }
  }
  for (const cloud of ctx.clouds) { try { await cloud.close(); } catch (error) { failure ??= error; } }
  try { await rm(ctx.root, {recursive: true, force: true, maxRetries: 3, retryDelay: 100}); }
  catch (error) { failure ??= error; }
  const result = {stage: name, status: failure ? 'FAIL' : ctx.guards.length ? 'GUARDED' : 'PASS', elapsed_ms: Date.now() - started};
  if (ctx.guards.length) result.guards = ctx.guards;
  if (failure) result.error = redact(failure.stack);
  summary.push(result);
  console.log(`${result.status} ${name}${failure ? ': ' + result.error : ctx.guards.length ? ': ' + ctx.guards.join('; ') : ''}`);
}
async function cloudFor(ctx, options) {
  const cloud = await startLoopbackSyncCloud(options);
  ctx.clouds.push(cloud);
  cloud.registerCanary(tail);
  return cloud;
}
async function multiDevice(ctx, v2Enabled) {
  const cloud = await cloudFor(ctx, {v2Enabled});
  const old = await device(ctx, oldRuntimeBin, {cloud});
  const modern = await device(ctx, newRuntimeBin, {cloud, shared: old.shared});
  const entries = [];
  for (const content of [longBody, 'blind-delete-' + randomUUID(), 'blind-conflict-' + randomUUID()]) entries.push(await remember(old, content));
  await sync(old); await sync(modern);
  for (const entry of entries) assert.equal((await show(modern, entry.id)).content, entry.content);
  const hits = await recall(modern, tail);
  assert(hits.hits.some(hit => hit.memory.id === entries[0].id), 'Recall must find token beyond character 800');
  assert(JSON.stringify(await tool(modern, 'memory_show', {id: entries[0].id})).includes(tail));
  plaintext(modern, entries);
  const added = await remember(modern, 'blind-new-plaintext-' + randomUUID());
  assert.equal(sqlite(modern, db => db.prepare('SELECT ciphertext FROM memories WHERE id=?').get(added.id)).ciphertext, '');
  const edited = longBody.slice(0, 650) + ' blind-tail-edited-' + randomUUID();
  cloud.registerCanary(edited.slice(650));
  await patch(modern, entries[0].id, edited);
  await api(modern, '/v1/memories/' + entries[1].id, {method: 'DELETE', status: 204});
  await sync(modern); await sync(old);
  assert.equal((await show(old, added.id)).content, added.content);
  assert.equal((await show(old, entries[0].id)).content, edited);
  await show(old, entries[1].id, 404);
  if (v2Enabled) {
    await patch(old, entries[2].id, 'conflicting old edit');
    await patch(modern, entries[2].id, 'conflicting new edit');
    await sync(old); await sync(modern); await sync(old);
    const state = await api(modern, '/v1/sync/status');
    assert(state.conflicts > 0 || state.conflict_history > 0, 'Runtime must surface retained conflict');
    assert(cloud.stats.receipts.some(receipt => receipt.status === 'conflict_saved'));
  } else {
    assert(cloud.stats.requests.some(request => request.path === '/push/batch'));
    assert(!cloud.stats.requests.some(request => request.path.startsWith('/v2/')));
  }
  assert(cloud.stats.pushRequests.length > 0);
  assert.deepEqual(cloud.stats.snifferViolations, []);
}
async function installManaged(d) {
  // Account registration uses the CLI's real supervision path, with an offline managed inventory.
  d.env.RSRS_BIN_DIR = join(d.env.RSRS_DATA_DIR, 'bin');
  const child = ownedProcess(newRuntimeBin, ['--version'], {env: d.env, cwd: d.root, stdio: ['ignore', 'pipe', 'pipe']});
  let output = '';
  child.child.stdout.setEncoding('utf8').on('data', chunk => { output += chunk; });
  child.child.stderr.resume();
  assert.equal((await child.closed).code, 0);
  const version = /^rsrs-runtime (\S+)\s*$/.exec(output)?.[1]; assert(version);
  const triple = `${{x64: 'x86_64', arm64: 'aarch64'}[process.arch]}-${{win32: 'pc-windows-msvc', linux: 'unknown-linux-gnu', darwin: 'apple-darwin'}[process.platform]}`;
  const suffix = process.platform === 'win32' ? '.exe' : '', binary = 'rsrs-runtime' + suffix;
  const directory = join(d.env.RSRS_BIN_DIR, 'runtime', version);
  await mkdir(directory, {recursive: true});
  await copyFile(newRuntimeBin, join(directory, binary));
  if (process.platform === 'linux') {
    const strip = ownedProcess('strip', ['--strip-debug', join(directory, binary)], {env: d.env, stdio: 'ignore'});
    assert.equal((await strip.closed).code, 0);
  }
  const bytes = await readFile(join(directory, binary)), sha = value => createHash('sha256').update(value).digest('hex');
  const digest = sha(bytes), binaryFile = `rsrs-runtime-${triple}${suffix}`;
  const core = JSON.stringify({schema_version: 1, target: triple, files: [{path: binary, sha256: digest}]});
  await writeFile(join(directory, 'core-runtime.json'), core);
  const metadata = JSON.stringify({schema_version: 2, runtime_version: version, tag: 'v' + version,
    target_triple: triple, source_commit: '1'.repeat(40), archive_file: `rsrs-runtime-${triple}.tar.gz`,
    archive_sha256: '0'.repeat(64), binary_file: binaryFile, binary_sha256: digest,
    protocol_range: {minimum: 1, maximum: 1}, capabilities: {offline_keygen_handoff: '1'},
    files: [{path: binaryFile, size: bytes.length, sha256: digest}, {path: 'core-runtime.json', size: Buffer.byteLength(core), sha256: sha(core)}]});
  await writeFile(join(d.env.RSRS_BIN_DIR, 'runtime.json'), JSON.stringify({version, sha256: digest,
    release: {metadata_json: metadata, metadata_sha256: sha(metadata)}}));
}
async function fullMatrix(ctx) {
  const d = await device(ctx, newRuntimeBin, {keyless: true});
  assert(!(await readdir(d.env.RSRS_DATA_DIR)).includes('session.json'));
  assert.equal((await api(d, '/api/health')).store_ready, true);
  await api(d, '/v1/status/light');
  const body = {content: 'keyless-idempotent-' + randomUUID(), idempotency_key: randomUUID()};
  const create = () => api(d, '/v1/memories', {method: 'POST', status: 201, body});
  const first = await create(), replay = await create();
  assert.equal(replay.id, first.id, 'idempotency_key replay must return the same memory');
  assert((await list(d)).items.some(item => item.id === first.id));
  assert.equal((await show(d, first.id)).content, body.content);
  await patch(d, first.id, body.content + ' patched');
  await recall(d, 'keyless');
  await poll(async () => {
    try { return await api(d, '/v1/memories/candidates', {method: 'POST', body: {content: body.content}}); }
    catch (error) { if (!error.message.includes('index_pending')) throw error; }
  }, 'candidates index');
  const second = await remember(d, 'keyless-merge-source');
  const merged = await api(d, '/v1/memories/merge', {method: 'POST', status: 201,
    body: {ids: [first.id, second.id], content: 'keyless merged body', title: 'Keyless merged'}});
  const diary = await api(d, '/v1/diary', {method: 'POST', body: {date: '2026-12-30', content: 'blind-diary-needle'}});
  const search = await api(d, '/v1/diary/search?query=blind-diary-needle&mode=lexical');
  assert(search.items.length > 0);
  const hit = search.items[0];
  const fragment = await api(d, '/v1/diary/fragment?' + new URLSearchParams({source_id: hit.source_id, fragment_id: hit.fragment_id}));
  assert(JSON.stringify(fragment).includes('blind-diary-needle'));
  const space = await api(d, '/v1/spaces', {method: 'POST', status: 201, body: {name: 'Blind scratch'}});
  assert((await api(d, '/v1/spaces')).spaces.some(item => item.id === space.id));
  await api(d, '/v1/spaces/' + space.id);
  await api(d, '/v1/spaces/' + space.id, {method: 'PATCH', body: {name: 'Blind renamed'}});
  await api(d, '/v1/spaces/' + space.id, {method: 'DELETE', status: 204});
  for (const path of ['/v1/organize/duplicates', '/v1/organize/tree-cure', '/v1/organize/suggestions']) {
    await poll(async () => {
      try { return await api(d, path); }
      catch (error) { if (!error.message.includes('index_pending')) throw error; }
    }, 'organize ' + path);
  }
  await mcp(d, 'initialize', {protocolVersion: '2025-03-26', capabilities: {}, clientInfo: {name: 'blind', version: '1'}});
  const names = (await mcp(d, 'tools/list')).tools.map(item => item.name);
  for (const name of ['memory_remember', 'memory_show', 'memory_recall', 'memory_list', 'memory_status']) assert(names.includes(name));
  const saved = await tool(d, 'memory_remember', {content: 'keyless MCP body', title: 'MCP blind', importance: 'important', force: true});
  assert(saved.summary.id);
  assert.equal((await show(d, saved.summary.id)).content, 'keyless MCP body');
  assert(JSON.stringify(await tool(d, 'memory_show', {id: merged.id})).includes('keyless merged body'));
  await tool(d, 'memory_recall', {query: 'keyless'});
  await tool(d, 'memory_list', {limit: 20}); await tool(d, 'memory_status');
  await command(d, ['status']);
  const cliSaved = await command(d, ['remember', 'keyless CLI body', '--title', 'CLI blind', '--importance', 'important', '--force']);
  const id = cliSaved.summary.id; assert(id);
  assert.equal((await command(d, ['show', id])).details.entry.content, 'keyless CLI body');
  await command(d, ['update', id, '--content', 'keyless CLI updated']);
  for (const args of [['list'], ['tree'], ['diary'], ['recall', 'keyless'], ['backup', join(d.root, 'backup.json')], ['forget', id], ['restore', id]]) await command(d, args);
  assert.equal((await show(d, id)).content, 'keyless CLI updated');
  await api(d, '/v1/memories/' + merged.id, {method: 'DELETE', status: 204});
  await show(d, merged.id, 404);
  const survivor = await remember(d, 'pre-onboarding-' + randomUUID());
  plaintext(d, [survivor, {id: diary.id, content: diary.content}]);
  assert.equal(sqlite(d, db => db.prepare('SELECT ciphertext FROM memories WHERE id=?').get(survivor.id)).ciphertext, '');
  // Test real keyless -> cloud onboarding across all OSes without writing host OS keyring entries.
  await d.runtime.stop();
  const cloud = await cloudFor(ctx); d.cloud = cloud; cloud.registerCanary(survivor.content);
  const entropy = randomBytes(18), salt = randomBytes(16), nonce = randomBytes(12);
  const superPassword = 'A3-' + entropy.toString('hex');
  const kek = hkdfSync('sha256', entropy, salt, Buffer.from('onememory:kek:v4'), 32);
  const cipher = createCipheriv('aes-256-gcm', kek, nonce);
  const wrapped = Buffer.concat([cipher.update(randomBytes(32)), cipher.final(), cipher.getAuthTag()]);
  const onboarded = await account(cloud);
  const session = {user: 'blind-onboarding', addr: cloud.url, token: onboarded.token, session_id: onboarded.session_id,
    vault_version: 4, kdf_salt: salt.toString('hex'), urk_nonce: nonce.toString('hex'), wrapped_urk: wrapped.toString('hex')};
  const sessionBytes = JSON.stringify(session);
  await writeFile(join(d.env.RSRS_DATA_DIR, 'session.json'), sessionBytes, {mode: 0o600});
  await http(cloud.url, '/api/self/vault', {method: 'POST', token: session.token,
    body: {version: 4, kdf_salt: session.kdf_salt, wrapped_urk: session.wrapped_urk, urk_nonce: session.urk_nonce}});
  d.fixture = {superPassword, sessionSha256: createHash('sha256').update(sessionBytes).digest('hex')};
  await start(d, newRuntimeBin);
  assert.equal((await show(d, survivor.id)).content, survivor.content);
  await sync(d); binding(d);
  assert(cloud.stats.pushRequests.length > 0);
  const remote = await http(cloud.url, '/pull', {token: session.token});
  assert(remote.blobs.some(blob => blob.id === survivor.id && blob.ciphertext && blob.nonce));
  assert.deepEqual(cloud.stats.snifferViolations, []);
}
async function upgrade(ctx) {
  const cloud = await cloudFor(ctx), d = await device(ctx, oldRuntimeBin, {cloud});
  const entries = [await remember(d, 'upgrade-cloud-one'), await remember(d, longBody)];
  await sync(d);
  entries.push(await remember(d, 'upgrade-pending-local-one'), await remember(d, 'upgrade-pending-local-two'));
  await poll(() => sqlite(d, db => db.prepare('SELECT count(*) AS n FROM core_artifacts').get().n >= 4), 'old upgrade index');
  sqlite(d, db => {
    assert.equal(db.prepare('PRAGMA user_version').get().user_version, 1);
    assert(db.prepare("SELECT count(*) AS n FROM sync_outbox WHERE state='pending' AND user='local'").get().n >= 2,
      'Dirty fixture must have two pending user=local outbox rows');
  });
  await d.runtime.stop();
  const dbPath = join(d.env.RSRS_DATA_DIR, 'rsrs.db');
  let activeModel;
  const activeHashes = new Map();
  {
    const db = new DatabaseSync(dbPath);
    try {
      const rows = db.prepare('SELECT memory_id, model, artifact FROM core_artifacts ORDER BY memory_id').all();
      assert.equal(rows.length, 4);
      activeModel = rows[0].model;
      for (const row of rows) {
        assert.equal(row.model, activeModel);
        activeHashes.set(row.memory_id, createHash('sha256').update(row.artifact).digest('hex'));
      }
      const retiredBlob = Buffer.alloc(32768, 7);
      const insertRetired = db.prepare("INSERT INTO core_artifacts(memory_id, model, source, artifact) VALUES(?, 'retired-legacy-generation-v0', 'old-source', ?)");
      for (let i = 0; i < 120; i++) insertRetired.run(`retired-${i}`, retiredBlob);
      const witnessTrigger = db.prepare("SELECT sql FROM sqlite_schema WHERE type='trigger' AND name='witness_source_update_v1'").get();
      if (witnessTrigger?.sql) db.exec('DROP TRIGGER witness_source_update_v1');
      db.prepare("UPDATE memories SET embedding=X'01020304'").run();
      if (witnessTrigger?.sql) db.exec(witnessTrigger.sql);
      db.exec('PRAGMA wal_checkpoint(TRUNCATE);');
    } finally {
      db.close();
    }
  }
  const sizeBefore = (await stat(dbPath)).size;
  await start(d, newRuntimeBin);
  assert((await readdir(d.env.RSRS_DATA_DIR)).some(name => name.startsWith('rsrs.db.bak-pre-v2-')));
  plaintext(d, entries);
  sqlite(d, db => {
    assert.equal(db.prepare("SELECT count(*) AS n FROM core_artifacts WHERE model='retired-legacy-generation-v0'").get().n, 0,
      'Retired core_artifacts generation must be pruned');
    const kept = db.prepare('SELECT memory_id, model, source, artifact FROM core_artifacts ORDER BY memory_id').all();
    assert.equal(kept.length, 4, 'All active-model vectors must be retained');
    for (const row of kept) {
      assert.equal(row.model, activeModel);
      assert.match(row.source, /^v2:[0-9a-f]{32}$/, 'Compacted artifact source must be short v2 token');
      assert.equal(createHash('sha256').update(row.artifact).digest('hex'), activeHashes.get(row.memory_id),
        'Vector artifact bytes must be preserved with zero recomputation');
    }
  });
  const sizeAfter = (await stat(dbPath)).size;
  assert(sizeAfter < sizeBefore * 0.5, `Expected VACUUM compaction: before=${sizeBefore}, after=${sizeAfter}`);
  for (const entry of entries) assert.equal((await show(d, entry.id)).content, entry.content);
  cloud.resetSniffer();
  await sync(d); binding(d);
  const pushed = cloud.stats.pushRequests.flatMap(request => request.body.items ?? [request.body]).map(item => (item.blob ?? item).id);
  for (const entry of entries.slice(2)) assert(pushed.includes(entry.id), 'Immediate sync omitted pending local row');
  await d.runtime.stop();
  const snapshot = () => sqlite(d, db => {
    db.exec('BEGIN');
    const state = {version: db.prepare('PRAGMA user_version').get(),
      memories: db.prepare('SELECT * FROM memories ORDER BY id').all(),
      meta: db.prepare('SELECT * FROM meta ORDER BY key').all(),
      sync_outbox: db.prepare('SELECT * FROM sync_outbox ORDER BY seq').all(),
      sqlite_schema: db.prepare('SELECT * FROM sqlite_schema ORDER BY type,name,tbl_name,rootpage').all()};
    db.exec('COMMIT');
    return state;
  });
  const before = snapshot();
  // A downgrade may refuse at startup or after explicit unlock; both must preserve the database.
  let refused = false;
  try { await start(d, oldRuntimeBin); } catch { refused = true; }
  await d.runtime.stop();
  assert(refused, 'Old Runtime unexpectedly accepted v2');
  assert(d.logs.includes('Unsupported local memory database version 2'), 'Expected explicit downgrade refusal diagnostic');
  assert.deepEqual(snapshot(), before, 'Downgrade refusal must preserve memories, meta, sync_outbox and sqlite_schema');
  assert.equal(sqlite(d, db => db.prepare('PRAGMA quick_check').get()).quick_check, 'ok');
}
async function parity(ctx) {
  const devices = [await device(ctx, oldRuntimeBin), await device(ctx, newRuntimeBin)];
  const corpus = Array.from({length: 9}, (_, n) => ({content: n === 8 ? longBody : `blind corpus ${n} ${'\u6d4b\u8bd5'.repeat(n)} EN`,
    title: 'Corpus ' + n, tags: ['blind', n % 2 ? 'odd' : 'even'], project: 'blind-project'}));
  const views = [];
  for (const d of devices) {
    const ids = new Map();
    for (const [index, item] of corpus.entries()) { const row = await remember(d, item.content, item); ids.set(row.id, index); }
    const diary = await api(d, '/v1/diary', {method: 'POST', body: {date: '2026-12-29', content: 'blind parity diary'}});
    ids.set(diary.id, 9);
    const status = await api(d, '/v1/status/light'); assert.equal(status.local_total, 10);
    await poll(() => sqlite(d, db => db.prepare('SELECT count(*) AS n FROM core_artifacts').get().n >= 10), 'full parity index');
    const page = await list(d); assert.equal(page.items.length, 10);
    const records = [];
    for (const row of page.items) {
      const full = await show(d, row.id);
      records.push({id: ids.get(row.id), content: full.content, title: full.title, tags: full.tags, project: full.project});
    }
    const top = [];
    for (const query of ['blind corpus', tail, '\u6d4b\u8bd5']) {
      const result = await recall(d, query);
      assert(result.hits.length > 0);
      const set = result.hits.map(hit => { const id = ids.get(hit.memory.id); assert.notEqual(id, undefined); return id; });
      top.push([...new Set(set)].sort((a, b) => a - b));
    }
    const diarySearch = await api(d, '/v1/diary/search?query=blind%20parity&mode=lexical');
    assert(diarySearch.items.length > 0);
    views.push({count: status.local_total, records: records.sort((a, b) => a.id - b.id), top,
      diary: diarySearch.items.map(item => ({id: ids.get(item.source_id), text: item.text, start: item.start, end: item.end}))});
  }
  assert.deepEqual(views[0], views[1], 'Blind logical corpus IDs, full bodies, Top-K ID sets and diary fragments must match');
}

try {
  assert.equal(process.argv.length, 5, 'Usage: plaintext-blind-suite.mjs <newRuntimeBin> <oldRuntimeBin> <cliBin>');
  for (const [binary, name] of [[newRuntimeBin, 'new Runtime'], [oldRuntimeBin, 'baseline Runtime'], [cliBin, 'CLI']]) await assertBinary(binary, name);
  await stage('1 Heterogeneous Multi-Device Sync', async ctx => { await multiDevice(ctx, true); await multiDevice(ctx, false); });
  await stage('2 Keyless Full-API Matrix and Cloud Onboarding', fullMatrix);
  await stage('3 Dirty Upgrade, Immediate Sync and Downgrade Refusal', upgrade);
  await stage('4 Same-Corpus A/B Blind Parity', parity);
} catch (error) { summary.push({stage: 'preflight', status: 'FAIL', error: redact(error.stack)}); }
console.log('SUMMARY ' + JSON.stringify({passed: summary.filter(item => item.status === 'PASS').length,
  failed: summary.filter(item => item.status === 'FAIL').length,
  guarded: summary.filter(item => item.status === 'GUARDED').length, stages: summary}));
if (summary.length !== 4 || summary.some(item => item.status !== 'PASS')) process.exitCode = 1;
