// Windows offline replay against the pinned public readers. Run from the checkout root.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createCipheriv, createDecipheriv, createHash, hkdfSync, randomBytes, randomUUID} from 'node:crypto';
import {copyFileSync, createReadStream, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {dirname, join, resolve} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {setTimeout as delay} from 'node:timers/promises';
import {isolatedEnv, loopbackPort, ownedProcess, withCleanup} from '../../targets.mjs';

assert.equal(process.platform, 'win32');
const binaries = realpathSync(process.argv[2]);
const bge = realpathSync(process.argv[3]);
const m3 = realpathSync(process.argv[4]);
async function checkModel(path, sha) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  assert.equal(hash.digest('hex'), sha, path);
}
await checkModel(join(bge, 'tokenizer.json'), '7dfbf1966ebf99d471c3796e9b457329d2b2182b817e144f1e904b957745c839');
await checkModel(join(bge, 'onnx', 'model.onnx'), '5e5619f7cca7380b824d329c157dba10bee7cc00d0c139e82fdb7906051b8e4f');
const target = resolve('target/history-363');
mkdirSync(target, {recursive: true});
assert.equal(realpathSync(target), target);
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const schema = join(import.meta.dirname, 'respire-1x-synthetic.db');
const vectors = readFileSync(new URL('../crypto/vault-v1-v4.json', import.meta.url));
assert.equal(digest(vectors), 'e7b82d4180c32960149f6a2ea1ca41f09e52b76d754f63bec6da7d242fec1e92');
assert.equal(digest(readFileSync(schema)), 'a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d');
const releases = readFileSync(join(import.meta.dirname, 'legacy-releases.csv'), 'utf8').split(/\r?\n/);
const readers = [
  ['first', 'respire-cli', 'v1.0.6-dev.37036634228'],
  ['firststable', 'respire-cli', 'v1.0.7'],
  ['old', 'respire-runtime', 'v1.0.21-dev.17'],
  ['stable', 'respire', 'runtime-v2.0.4'],
  ['preview', 'respire', 'runtime-v2.0.5-dev.1'],
];
function pinned(name, sha) {
  const binary = join(binaries, name + '.exe');
  assert.equal(digest(readFileSync(binary)), sha, name);
  return binary;
}
const seed = pinned('build/debug/seed', 'cd20af423b4692270b2c2f76eca0eb03c630cddeb1fb2802a7777b570b5e99ca');
const receipts = pinned('build/debug/receipts', 'f35426a8921415a0c78494b3402a1464583da0f92d88b2a0f47770a66a75a4d3');
const id = 'aaaaaaaa-0000-4000-8000-000000000001';
const parent = 'bbbbbbbb-0000-4000-8000-000000000002';
const future = 'cccccccc-0000-4000-8000-000000000003';
const futureMove = 'eeeeeeee-0000-4000-8000-000000000005';
const rawMove = 'ffffffff-0000-4000-8000-000000000006';
const second = 'dddddddd-0000-4000-8000-000000000004';
const user = 'card018-public-synthetic';
const at = '2026-01-01T00:00:00.000Z';
const original = {
  kind: ' Context ', tags: 'red,blue', title: 'original', content: '\u754c'.repeat(620) + '🌱tail',
  user, computer: 'fixture', project: 'history', created_at: at, updated_at: at, parent_id: '',
  emotion: 0.5, importance: 'important', device: 'fixture', modified_by: 'fixture', see_also: [future, parent],
};
const extended = {...original, kind: 'knowledge', memory_contract: 1, artifact: {path: 'example.txt', future: {values: [null, 2, 'x']}}};

async function isolated(run) {
  const root = mkdtempSync(join(target, 'case-'));
  return withCleanup(async () => {
    const port = await loopbackPort();
    assert(port > 0 && port !== 15169);
    const token = randomBytes(32).toString('hex');
    const env = {...isolatedEnv(root, port, token), RSRS_DATA_DIR: root, RSRS_NO_AUTOSYNC: '1',
      ONEMEMORY_DATA_DIR: root, ONEMEMORY_RPC_PORT: String(port), ONEMEMORY_RPC_TOKEN: token,
      ONEMEMORY_NO_AUTOSYNC: '1', HTTPS_PROXY: 'http://127.0.0.1:1', HTTP_PROXY: 'http://127.0.0.1:1'};
    return run({root, port, token, env});
  }, async () => {
    assert.equal(dirname(realpathSync(root)), target);
    assert.equal(realpathSync(root), root);
    rmSync(root, {recursive: true, maxRetries: 5, retryDelay: 200});
  });
}

function invoke({root, env}, binary, args, input) {
  const result = spawnSync(binary, args, {cwd: root, env, input, encoding: 'utf8', windowsHide: true, timeout: 60000});
  if (result.error) throw result.error;
  assert.notEqual(result.status, null);
  return result;
}

// Seed the offline profile selection before the first Runtime open.
async function selectM3(db, root) {
  const model = 'm3';
  const profile = {
    id: model,
    embedding: {model_id: 'Xenova/bge-m3', revision: '4de13258303883538bd53b696b452bf8099f0858',
      dimensions: 1024, max_tokens: 512, pooling: 'cls', normalize: true, query_prefix: '',
      document_prefix: '', pad_token_id: 0, pad_to_max_tokens: false},
    onnx: {input_ids: 'input_ids', attention_mask: 'attention_mask', token_type_ids: 'token_type_ids', output: 'last_hidden_state'},
    weights: {path: join(root, 'onnx', 'model_fp16.onnx'), size: 1133992936,
      sha256: '4f1a646a3d4f39985589e9991a717044ede8278617fe55e3d246838bc05055e9'},
    tokenizer: {path: join(root, 'tokenizer.json'), size: 17082821,
      sha256: '6710678b12670bc442b99edc952c4d996ae309a7020c1fa0096dd245c2faf790'},
  };
  await checkModel(profile.weights.path, profile.weights.sha256);
  await checkModel(profile.tokenizer.path, profile.tokenizer.sha256);
  const selection = {model, backend: 'onnx', engine: 'cpu', variant: 'fp16', profile,
    backend_profile: {id: 'onnx', backend: 'onnx'}, generation: randomUUID()};
  const sql = new DatabaseSync(db);
  try {
    sql.prepare('INSERT INTO meta(key,value) VALUES(?,?)').run('embedding.active.selection.v1', JSON.stringify(selection));
  } finally { sql.close(); }
}

async function prepare(ctx) {
  const {root, token, env, mono, dev17} = ctx;
  const domain = mono ? 'onememory' : 'rsrs';
  const vector = JSON.parse(vectors).vectors.find(v => v.version === (mono || dev17 ? 3 : 4) && v.domain === domain);
  const {kdf_salt, urk_nonce, wrapped_urk, unlock_factor} = vector;
  if (mono) env.ONEMEMORY_MODEL_DIR = bge;
  if (dev17) env.RSRS_M3_DIR = m3;
  // Public test vectors only. Supply every legacy factor before any native-store fallback.
  const legacy = vector.version === 3 ? {pass: 'synthetic', super: unlock_factor, secret_key: vector.secret_key} : {};
  const session = JSON.stringify({user, addr: 'http://127.0.0.1:1', vault_version: vector.version,
    kdf_salt, urk_nonce, wrapped_urk, ...legacy});
  mkdirSync(join(root, 'runtime'));
  writeFileSync(join(root, 'runtime', 'token'), token);
  writeFileSync(join(root, 'session.json'), session);
  const db = join(root, domain + '.db');
  // Later witness triggers call functions unavailable to the original CLI.
  if (mono) {
    const empty = invoke(ctx, ctx.binary, ['--direct', '--json', 'show', id]);
    assert.equal(JSON.parse(empty.stdout).status, 'fail');
  } else copyFileSync(schema, db);
  if (dev17) await selectM3(db, env.RSRS_M3_DIR);
  const key = hkdfSync('sha256', Buffer.from(vector.expected_urk_hex, 'hex'), Buffer.alloc(0), domain + ':data:v1', 32);
  const ancestor = {...original, see_also: []};
  const rows = [[id, original], [parent, ancestor], [second, ancestor],
    [future, extended], [futureMove, extended], [rawMove, original]];
  for (const [rowId, payload] of rows) {
    const nonce = randomBytes(12);
    const cipher = createCipheriv('aes-256-gcm', key, nonce);
    const bytes = Buffer.concat([cipher.update(JSON.stringify(payload)), cipher.final(), cipher.getAuthTag()]);
    const ciphertext = (mono ? '' : 'rsrs:v1:') + bytes.toString('hex');
    const result = invoke(ctx, seed, [db], JSON.stringify({id: rowId, user, ciphertext, nonce: nonce.toString('hex')}));
    assert.equal(result.status, 0);
  }
  return {...ctx, session, unlock_factor, db, key};
}

function snapshot({db}) {
  const sql = new DatabaseSync(db, {readOnly: true});
  try {
    sql.exec('BEGIN');
    const ops = sql.prepare('SELECT * FROM sync_outbox ORDER BY seq').all();
    const heads = sql.prepare('SELECT id,dirty,deleted,updated_at,ciphertext,nonce FROM memories ORDER BY id').all();
    return {ops, heads};
  } finally { sql.close(); }
}

function decode({key}, row) {
  const bytes = Buffer.from(row.ciphertext.replace(/^rsrs:v1:/, ''), 'hex');
  const decipher = createDecipheriv('aes-256-gcm', key, Buffer.from(row.nonce, 'hex'));
  decipher.setAuthTag(bytes.subarray(-16));
  return JSON.parse(Buffer.concat([decipher.update(bytes.subarray(0, -16)), decipher.final()]));
}

async function commands(ctx, run) {
  const {binary, mono, dev17, root, env, port, token, sha, session, unlock_factor} = ctx;
  if (mono) return run(args => {
    const result = invoke(ctx, binary, ['--direct', '--json', ...args]);
    const envelope = JSON.parse(result.stdout);
    return {ok: result.status === 0, envelope};
  });
  const url = 'http://127.0.0.1:' + port;
  const runner = ownedProcess(binary, ['serve', '--host', '127.0.0.1', '--port', String(port), '--data-dir', root],
    {cwd: root, env, stdio: 'ignore'});
  const canonical = path => realpathSync(path).toLowerCase().replace(/^..[?]./, '');
  async function health() {
    runner.assertRunning();
    const response = await fetch(url + '/api/health', {redirect: 'error', signal: AbortSignal.timeout(2000)});
    assert.equal(response.status, 200);
    const h = await response.json();
    const published = JSON.parse(readFileSync(join(root, 'runtime', 'endpoint.json'), 'utf8'));
    for (const identity of [published, h]) {
      assert.equal(identity.pid, runner.child.pid);
      assert.equal(identity.image_sha256, sha);
      assert.equal(canonical(identity.data_dir), canonical(root));
    }
    assert.equal(canonical(h.image_path), canonical(binary));
    assert.equal(published.url, url);
    assert(h.instance_id && published.instance_id === h.instance_id);
    return h;
  }
  try {
    const deadline = Date.now()+25000;
    let initial;
    while (!initial?.startup_complete) {
      assert(Date.now()<deadline, 'startup timed out');
      await delay(120);
      try { initial = await health(); }
      catch (e) { if (e.cause?.code !== 'ECONNREFUSED' && e.code !== 'ENOENT') throw e; }
    }
    const {instance_id, generation, account_id} = initial;
    async function post(path, body) {
      const current = await health();
      assert.equal(current.instance_id, instance_id);
      const response = await fetch(url+path, {method: 'POST', redirect: 'error', signal: AbortSignal.timeout(60000),
        headers: {Authorization: 'Bearer '+token, 'Content-Type': 'application/json'}, body: JSON.stringify(body)});
      assert.equal(response.status, 200, path+' '+response.status);
      return response.json();
    }
    if (!dev17) {
      const unlocked = await post('/api/runtime/unlock', {schema_version: 2, profile: root, session_sha256: digest(session),
        instance_id, generation, super_password: unlock_factor, login_password: null, legacy_secret: null,
        provider_update: {kind: 'replace', credentials: []}});
      assert.equal(unlocked.store_ready, true);
    }
    assert.equal((await health()).store_ready, true);
    return await run(async args => {
      const requestId = randomUUID();
      const result = await post('/api/rpc', {v: 1, id: requestId, operation_id: requestId, idempotency_key: requestId,
        scope: {instance_id, generation, account_id}, method: 'cli.exec', args: ['--json', ...args]});
      assert.equal(result.id, requestId);
      return result;
    });
  } finally { await runner.stop(); }
}

function verifyMutation(ctx, before, after, rowId, expected, deleted) {
  assert.deepEqual(after.ops.slice(0, -1), before.ops);
  const op = after.ops.at(-1);
  const previous = before.ops.findLast(row => row.id === rowId);
  assert.equal(op.parent_op_id, previous?.op_id ?? null);
  assert(op.op_id && op.seq > (before.ops.at(-1)?.seq ?? 0));
  assert.equal(op.id, rowId);
  assert.equal(op.state, 'pending');
  assert.equal(op.deleted, Number(deleted));
  const other = snapshot => snapshot.heads.filter(row => row.id !== rowId);
  assert.deepEqual(other(after), other(before));
  const head = after.heads.find(row => row.id === rowId);
  assert.equal(head.dirty, 1);
  for (const field of ['ciphertext', 'nonce', 'deleted', 'updated_at']) assert.equal(head[field], op[field]);
  const payload = decode(ctx, op);
  assert(payload.updated_at !== at && payload.modified_by);
  const wanted = {...expected, updated_at: payload.updated_at};
  if (!previous && expected.title !== original.title) wanted.modified_by = payload.modified_by;
  // Pin the exact historical loss. These omissions block compatibility acceptance.
  if (ctx.mono) {
    delete wanted.see_also;
    delete wanted.memory_contract;
    delete wanted.artifact;
  }
  assert.deepEqual(payload, wanted, 'unexpected payload delta');
  return payload;
}

async function exercise(ctx) {
  const {mono} = ctx;
  let current = original;
  const initial = snapshot(ctx);
  assert.equal(initial.ops.length, 0);
  assert.equal(initial.heads.length, 6);
  for (const row of initial.heads) {
    if ([future, futureMove].includes(row.id)) assert.deepEqual(decode(ctx, row), extended);
    if ([id, rawMove].includes(row.id)) assert.deepEqual(decode(ctx, row), original);
  }
  async function show(command) {
    const result = await command(['show', id]);
    assert.equal(result.ok, true);
    const entry = result.envelope.details.entry;
    assert.equal(entry.id, id);
    assert.equal(entry.content, original.content);
    assert.equal(entry.title, current.title);
    assert.equal(entry.parent_id ?? '', current.parent_id);
  }
  let accepted = 0;
  let refused = 0;
  await commands(ctx, async command => {
    await show(command);
    assert.deepEqual(snapshot(ctx), initial);
    async function change(args, expected) {
      const before = snapshot(ctx);
      const result = await command(args);
      const after = snapshot(ctx);
      if (expected instanceof RegExp) {
        assert.equal(result.ok, false);
        assert.equal(result.envelope.status, 'fail');
        assert.match(result.envelope.errors[0], expected);
        assert.deepEqual(after, before, 'refusal changed heads or queue');
        refused++;
        return;
      }
      assert.equal(result.ok, true, args[0]);
      assert.equal(result.envelope.command, args[0]);
      accepted++;
      return verifyMutation(ctx, before, after, args[1], expected, args[0]==='forget');
    }
    const unsupported = /unsupported_metadata: unknown metadata fields/;
    const edited = {...original, title: 'edited', kind: 'context'};
    current = await change(['update', id, '--title', 'edited'], edited);
    await change(['attach', rawMove, '--parent', parent], {...original, parent_id: parent});
    for (const destination of [parent, second]) {
      current = await change(['attach', id, '--parent', destination], {...current, parent_id: destination});
    }
    await change(['attach', id, '--parent', id], /cannot attach to itself/);
    await change(['update', future, '--title', 'extended'], mono ? {...extended, title: 'extended'} : unsupported);
    await change(['attach', futureMove, '--parent', parent], mono ? {...extended, parent_id: parent} : unsupported);
    await show(command);
  });
  const saved = snapshot(ctx);
  assert.equal(saved.ops.length, accepted);
  await commands(ctx, async command => {
    await show(command);
    assert.deepEqual(snapshot(ctx), saved, 'restart changed heads or queue');
    const removed = await command(['forget', id]);
    assert.equal(removed.ok, true, 'forget');
    verifyMutation(ctx, saved, snapshot(ctx), id, current, true);
  });
  const deleted = snapshot(ctx);
  await commands(ctx, async command => {
    const result = await command(['show', parent]);
    assert.equal(result.ok, true);
    assert.equal(result.envelope.details.entry.id, parent);
    assert.deepEqual(snapshot(ctx), deleted, 'restart changed tombstone or queue');
  });
  assert.deepEqual(snapshot(ctx), deleted);
  console.log('writes='+(accepted+1), 'refused='+refused, 'restart='+saved.ops.length, 'deletedRestart='+deleted.ops.length,
    'kind=context', mono ? 'LOSS=links+contract+artifact' : 'nested=refused');
}
await isolated(ctx => {
  const result = invoke(ctx, receipts, []);
  assert.equal(result.status, 0);
  assert.equal(result.stdout.trim(), 'restart=3 rejected_parent_pending=2 rejected_head_dirty=0 history_after_maintenance=2');
  console.log(result.stdout.trim());
});
for (const [name, repo, tag] of readers) {
  const line = releases.find(row=>row.startsWith(repo+','+tag+','));
  const sha = line.split(',')[8];
  const binary = pinned(name, sha);
  console.log(tag);
  await isolated(async ctx => {
    const prepared = await prepare({...ctx, sha, binary, mono: repo === 'respire-cli', dev17: name === 'old'});
    await exercise(prepared);
  });
}
