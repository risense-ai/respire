import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {loopbackPort} from '../../targets.mjs';
import {openPayload, richPayload, sealPayload, sha256} from './preview-privacy-source.mjs';
import {migratedDevice} from './preview-device.mjs';
import {assertRefusal, assertRewrite, localOldRewrite, readRewrite, seedRewriteSource} from './rich-rewrite-407.mjs';
import {assertOriginalExport, assertUnknownBlocked, historicalBlob, syncTerminal} from './rich-unknown-407.mjs';
import {verifyLegacyCold} from './rich-cold-407.mjs';

test('old cold reclaim requires server originals and exact retained heads, never pending or business loss', () => {
  const blob = {id: 'id', user: 'routing', ciphertext: 'sealed', nonce: 'nonce', updated_at: 'outer', deleted: false};
  const wire = JSON.stringify(blob);
  const table = rows => ({columns: [], rows});
  const before = {schema: [], tables: {memories: table([{id: 'id', content: 'complete'}]),
    sync_outbox: table([{...blob, deleted: {integer: '0'}, seq: {integer: '1'}, op_id: 'op', state: 'applied'}]),
    sync_inbox: table([{id: 'id', epoch: 'epoch', rev: {integer: '1'}, status: 'applied', decode_error: '', wire}]),
    sync_remote_heads: table([{id: 'id', wire}]), sync_resolution_outbox: table([])}};
  const cold = structuredClone(before);
  cold.tables.sync_outbox.rows = []; cold.tables.sync_inbox.rows = [];
  verifyLegacyCold(before, cold, [blob]);
  for (const mutation of [b => b.tables.sync_outbox.rows[0].state = 'pending',
    b => b.tables.sync_inbox.rows[0].decode_error = 'unsupported',
    b => b.tables.sync_inbox.rows[0].status = 'conflict_saved',
    b => b.tables.sync_outbox.rows.push({...b.tables.sync_outbox.rows[0], seq: {integer: '2'}, state: 'pending', parent_op_id: 'op'})]) {
    const bad = structuredClone(before); mutation(bad);
    assert.throws(() => verifyLegacyCold(bad, cold, [blob]));
  }
  for (const mutation of [c => c.tables.memories.rows[0].content = 'loss',
    c => c.tables.sync_remote_heads.rows[0].wire = 'loss']) {
    const bad = structuredClone(cold); mutation(bad);
    assert.throws(() => verifyLegacyCold(before, bad, [blob]));
  }
  assert.throws(() => verifyLegacyCold(before, cold, []));
  assert.throws(() => verifyLegacyCold(before, cold, [{...blob, ciphertext: 'different'}]));
  const legacy = structuredClone(before);
  legacy.tables.sync_outbox.rows[0].state = 'legacy';
  assert.throws(() => verifyLegacyCold(legacy, cold, [blob]), 'Legacy reclamation requires an identical local original');
  const dependency = structuredClone(before);
  dependency.tables.sync_inbox.rows[0].op_id = 'op';
  const retainedUpload = structuredClone(dependency);
  retainedUpload.tables.sync_inbox.rows = [];
  assert.throws(() => verifyLegacyCold(dependency, retainedUpload, [blob]), 'Incoming receipt needed by retained upload survives');
});

test('product conflict export requires exact authenticated original bytes and envelope', () => {
  const raw = ' {"future": [17, true, null], "content":"tail"} ';
  const source = {receipt: {id: 'id', routing_user: 'routing', routing_updated_at: 'outer', raw, raw_sha256: sha256(raw)}};
  const record = {id: 'id', user: 'routing', updated_at: 'outer', deleted: false, payload_json: raw};
  const envelope = {command: 'sync-history', summary: {complete_export: true},
    details: [{reason: 'incoming_compatibility_field_loss', record}]};
  assertOriginalExport(envelope, source);
  for (const change of [r => r.payload_json = JSON.stringify(JSON.parse(raw)), r => r.user = 'business',
    r => r.deleted = true, r => r.updated_at = 'business']) {
    const bad = structuredClone(envelope); change(bad.details[0].record);
    assert.throws(() => assertOriginalExport(bad, source));
  }
});

test('unknown sync refusal requires visible unsupported cause and every original memory cell', () => {
  const operation = {state: 'failed', error: {code: 'operation_failed', retryable: false}};
  const status = {status: 200, data: {state: 'error', remote_configured: true,
    error: 'unsupported_metadata: unknown metadata fields'}};
  const neighbor = {id: 'neighbor', user: 'routing', updated_at: 'outer', ciphertext: 'cipher', nonce: 'nonce',
    deleted: {integer: '0'}, dirty: {integer: '0'}, value: {integer: '1'}};
  const acknowledged = {...neighbor, deleted: false};
  const before = {database: {tables: {memories: {rows: [neighbor]}}},
    raw: 'complete original', payload: {unknown: [1, null]}};
  assertUnknownBlocked(operation, status, before, structuredClone(before));
  for (const bad of [{...status, status: 503}, {...status, data: {...status.data, error: 'network unavailable'}},
    {...status, data: {...status.data, remote_configured: false}}]) {
    assert.throws(() => assertUnknownBlocked(operation, bad, before, before));
  }
  assert.throws(() => assertUnknownBlocked({...operation, state: 'completed'}, status, before, before));
  const lost = structuredClone(before);
  lost.database.tables.memories.rows[0].value = 1;
  assert.throws(() => assertUnknownBlocked(operation, status, before, lost));
  const pending = structuredClone(before);
  pending.database.tables.memories.rows[0].dirty = {integer: '1'};
  assertUnknownBlocked(operation, status, pending, before, {acknowledged: [acknowledged]});
  assert.throws(() => assertUnknownBlocked(operation, status, pending, before));
  const mutated = structuredClone(before);
  mutated.database.tables.memories.rows[0].value = {integer: '2'};
  assert.throws(() => assertUnknownBlocked(operation, status, pending, mutated, {acknowledged: [acknowledged]}));
  for (const patch of [{user: 'other'}, {updated_at: 'wrong'}, {deleted: true}, {nonce: 'wrong'}]) {
    assert.throws(() => assertUnknownBlocked(operation, status, pending, before, {acknowledged: [{...acknowledged, ...patch}]}));
  }
});

test('historical wire recipe keeps routing time distinct and authenticates every payload field', () => {
  const urk = randomBytes(32), payload = richPayload([]).payload;
  const raw = JSON.stringify(payload);
  const source = {urk, sealed: sealPayload(raw, urk), receipt: {id: 'historical', raw,
    raw_sha256: sha256(raw), payload, routing_updated_at: '2026-01-01T00:00:00Z'}};
  const wire = historicalBlob(source);
  assert.equal(wire.updated_at, source.receipt.routing_updated_at);
  assert.notEqual(wire.updated_at, payload.updated_at);
  assert.equal(openPayload(wire, urk), raw);
  assert(!Object.hasOwn(wire, 'user'));
  const bad = {...source, receipt: {...source.receipt, raw_sha256: 'incorrect'}};
  assert.throws(() => historicalBlob(bad));
});

test('terminal sync polling preserves failed receipt and never accepts admission refusal', async () => {
  const completed = {state: 'completed'}, failed = {state: 'failed', error: {code: 'operation_failed'}};
  for (const receipt of [completed, failed]) {
    const replies = [{status: 202, data: {operation_id: 'fixture'}}, {status: 200, data: receipt}];
    assert.deepEqual(await syncTerminal({request: async () => replies.shift()}), receipt);
  }
  await assert.rejects(syncTerminal({request: async () => ({status: 409, data: {code: 'sync_unconfigured'}})}));
});

test('independent incoming oracle preserves supplied fields and recognizes only structured V1 defaults', () => {
  const urk = randomBytes(32), payload = {title: 'native-basic', future: {values: [null, true, 17]}};
  const sealed = sealPayload(JSON.stringify(payload), urk);
  const wire = {id: 'incoming', user: 'routing', updated_at: 'outer', deleted: false, ...sealed};
  const before = {database: {tables: {memories: {rows: []}}}, payload: {original: true}};
  const after = {...before, database: {tables: {memories: {rows: [{...wire, deleted: {integer: '0'}, content: 'structured', dirty: {integer: '0'}}]}}}};
  const projected = {supersedes: '', superseded_by: '', see_also: [], memory_contract: 0, summary: null,
    source_refs: [], valid_until: null, review_at: null, artifact: null, verification: null, ...payload};
  const incoming = {urk, remote: [wire], payloads: {incoming: projected}};
  const operation = {state: 'failed', error: {code: 'operation_failed', retryable: false}};
  const status = {status: 200, data: {state: 'error', remote_configured: true,
    error: 'invalid payload metadata: unsupported_metadata: unknown metadata fields'}};
  assertUnknownBlocked(operation, status, before, after, incoming);
  const plain = structuredClone(after);
  plain.database.tables.memories.rows[0].ciphertext = '';
  plain.database.tables.memories.rows[0].nonce = '';
  assertUnknownBlocked(operation, status, before, plain, incoming);
  for (const mutation of [p => delete p.future, p => p.future.values[2] = '17', p => p.summary = 'invented']) {
    const bad = structuredClone(projected); mutation(bad);
    assert.throws(() => assertUnknownBlocked(operation, status, before, after, {...incoming, payloads: {incoming: bad}}));
  }
});

test('refusal oracle rejects missing links, owner failures, disabled gates and original mutation', () => {
  const before = {database: {memories: [{ciphertext: 'original'}], pending: [1]}, raw: 'complete original'};
  const reply = {status: 400, data: {code: 'invalid_metadata', retryable: false}};
  assertRefusal(reply, before, structuredClone(before));
  for (const status of [401, 403, 404, 503]) assert.throws(() => assertRefusal({...reply, status}, before, before));
  assert.throws(() => assertRefusal({...reply, data: {...reply.data, code: 'memory_metadata_v1_disabled'}}, before, before));
  const changed = structuredClone(before);
  changed.database.pending = [];
  assert.throws(() => assertRefusal(reply, before, changed));
});

test('frozen unmarked onememory vector verifies the actual old-writer reader', async () => {
  const bytes = await readFile(new URL('../crypto/vault-v1-v4.json', import.meta.url));
  assert.equal(sha256(bytes), 'e7b82d4180c32960149f6a2ea1ca41f09e52b76d754f63bec6da7d242fec1e92');
  const vector = JSON.parse(bytes).vectors.find(v => v.domain === 'onememory' && v.version === 4);
  assert.equal(openPayload({ciphertext: vector.data.ciphertext, nonce: vector.data.nonce_hex},
    Buffer.from(vector.expected_urk_hex, 'hex')), vector.data.expected_utf8);
});

test('old rewrite oracle rejects unrelated scalar, type, presence and nested losses', () => {
  const before = {envelope: {id: 'fixture', user: 'routing', updated_at: '2026-01-01T00:00:00Z', deleted: 0},
    payload: richPayload([]).payload};
  const patch = {title: 'intentional-title'};
  const author = 'independent-control-author';
  const after = {envelope: {...before.envelope, updated_at: '2026-01-02T00:00:00Z'},
    payload: {...structuredClone(before.payload), ...patch, updated_at: '2026-01-02T00:00:00Z', modified_by: author}};
  assertRewrite(before, after, patch, author);
  for (const mutate of [p => p.content = p.content.slice(0, 500), p => p.emotion = String(p.emotion),
    p => delete p.artifact.future.null_value, p => p.verification.evidence.reverse(), p => delete p.source_refs[0].required,
    p => p.user = 'routing', p => p.future.values[0] = 18]) {
    const bad = structuredClone(after);
    mutate(bad.payload);
    assert.throws(() => assertRewrite(before, bad, patch, author), assert.AssertionError);
  }
});

const old = process.env.RESPIRE_PRIVACY_359;
const preview = process.env.RESPIRE_PRIVACY_PREVIEW;
const cli = process.env.RESPIRE_PRIVACY_CLI;
for (const kind of ['known', 'unknown']) test('actual #359 local rich ' + kind + ' title and reparent, exact or original-preserving refusal',
  {skip: !(old && preview && cli) && 'Set the three RESPIRE_PRIVACY binary variables', timeout: 180_000}, async () => {
    const retained = process.env.RESPIRE_407_EVIDENCE;
    const root = retained ? join(retained, kind) : await mkdtemp(join(tmpdir(), 'respire-407-'));
    await mkdir(join(root, 'logs'), {recursive: true});
    try {
      const account = {user: 'synthetic-407-routing', urk: randomBytes(32), token: 'synthetic-unused',
        addr: 'http://127.0.0.1:' + await loopbackPort()};
      const receipt = await localOldRewrite(old, preview, account, cli, kind, root);
      assert.equal(receipt.payload.importance, 'important', 'Association-bearing specimen must be writable');
      if (kind === 'known') assert(receipt.old_rewrites.every(result => result.decision === 'EXACT_REWRITE'),
        'Known positive control must exercise actual rewrites, not unrelated semantic refusal');
      receipt.binaries = {old: sha256(await readFile(old)), preview: sha256(await readFile(preview)), cli: sha256(await readFile(cli))};
      await writeFile(join(root, 'receipt.json'), JSON.stringify(receipt, null, 2) + '\n', {flag: 'wx'});
      console.log(kind, JSON.stringify(receipt.old_rewrites.map(({status, decision}) => ({status, decision}))));
    } finally { if (!retained) await rm(root, {recursive: true, force: true, maxRetries: 3}); }
  });

for (const kind of ['known', 'unknown']) test('actual Preview rich ' + kind + ' SQL reader preserves original types through conversion and cold restart',
  {skip: !(old && preview && cli) && 'Set the three RESPIRE_PRIVACY binary variables', timeout: 180_000}, async () => {
    const retained = process.env.RESPIRE_407_EVIDENCE;
    const root = retained ? join(retained, 'preview-' + kind) : await mkdtemp(join(tmpdir(), 'respire-407-reader-'));
    await mkdir(join(root, 'logs'), {recursive: true});
    try {
      const account = {user: 'synthetic-407-reader', urk: randomBytes(32), token: 'synthetic-unused',
        addr: 'http://127.0.0.1:' + await loopbackPort()};
      await migratedDevice(old, preview, account, 'synthetic-407-reader-tail', async (target, check, source) => {
        assert.deepEqual(readRewrite(source.databasePath, source.receipt.id, source.urk).payload, source.receipt.payload);
        await check(target);
      }, root, {markers: [], cli, kind, mode: 'controlled_writers', seed: seedRewriteSource});
    } finally { if (!retained) await rm(root, {recursive: true, force: true, maxRetries: 3}); }
  });
