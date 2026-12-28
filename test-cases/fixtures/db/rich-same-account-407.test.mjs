import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {goldenSnapshot} from '../../../scripts/e2e/golden-db-upgrade.mjs';
import {assertControlledGate, assertDefaultGate, assertIncomingOriginal, assertOriginalMemories, collectGatePair, changedTables, databaseManifest, gateValues, responseEvidence} from './rich-same-account-407.mjs';

test('response evidence distinguishes real replies from emulation and proxy errors without changing bytes', () => {
  const bytes = Buffer.from('{"blobs":[]}');
  for (const origin of ['server', 'emulated_404', 'proxy_error']) {
    const record = responseEvidence(17, {cell: 'old', phase: 'receiver_first_sync'}, origin, 409, bytes);
    assert.equal(record.request_id, 17);
    assert.equal(record.origin, origin);
    assert.equal(record.status, 409);
    assert.equal(record.body_base64, 'eyJibG9icyI6W119');
    assert.deepEqual(Buffer.from(record.body_base64, 'base64'), bytes);
  }
  assert.throws(() => responseEvidence(1, {}, 'unknown', 200, bytes));
});

test('failed old control never prevents the Preview cell from being collected or turns into PASS', async () => {
  const calls = [];
  const results = await collectGatePair(async origin => {
    calls.push(origin);
    if (origin === 'old') throw new Error('retained control failure');
    return {writer_origin: origin, qualification: 'HOLD', decision: 'FAILED_WITH_CAPTURED_DETAIL; NOT_ACCEPTANCE'};
  });
  assert.deepEqual(calls, ['old', 'preview']);
  assert.equal(results[0].decision, 'HARNESS_FAILED');
  assert.equal(results[0].error, 'retained control failure');
  assert(results.every(value => value.qualification === 'HOLD'));
});

test('default gate oracle rejects enabled, changed and malformed receiver policy', () => {
  const missing = {memory_metadata_v1_enabled: null, memory_metadata_v1_mode: null};
  assertDefaultGate(missing, missing);
  for (const change of [{memory_metadata_v1_enabled: '1'}, {memory_metadata_v1_enabled: 'garbage'},
    {memory_metadata_v1_mode: 'controlled_writers'}]) {
    const invalid = {...missing, ...change};
    assert.throws(() => assertDefaultGate(invalid, invalid));
    assert.throws(() => assertDefaultGate(missing, invalid));
  }
});

test('controlled receiver oracle requires enabled configuration and refuses gate loss or isolated mode', () => {
  const enabled = {memory_metadata_v1_enabled: '1', memory_metadata_v1_mode: 'controlled_writers'};
  assertControlledGate(enabled, enabled);
  for (const invalid of [
    {memory_metadata_v1_enabled: null, memory_metadata_v1_mode: null},
    {...enabled, memory_metadata_v1_enabled: '0'},
    {...enabled, memory_metadata_v1_mode: 'isolated'},
    {...enabled, memory_metadata_v1_mode: null},
  ]) {
    assert.throws(() => assertControlledGate(invalid, invalid));
    assert.throws(() => assertControlledGate(enabled, invalid));
    assert.throws(() => assertDefaultGate(enabled, invalid));
  }
});

test('failed receive preserves originals exactly while independently retaining newly imported rows in evidence', () => {
  const before = {columns: ['id', 'content'], rows: [{id: 'original', content: {integer: '17'}}]};
  const after = {...before, rows: [...before.rows, {id: 'incoming', content: 'retained new neighbor'}]};
  assertOriginalMemories(before, after);
  assert.throws(() => assertOriginalMemories(before, {...after, rows: after.rows.slice(1)}));
  assert.throws(() => assertOriginalMemories(before, {...after, rows: [{id: 'original', content: '17'}]}));
});

test('new receive oracle rejects routing, deletion, ciphertext and business type loss', () => {
  const original = {envelope: {id: 'id', user: 'route', updated_at: 'outer-time', deleted: false},
    ciphertext: 'cipher', nonce: 'nonce', payload_json: '{"updated_at":"business-time","extension":[17,true,null]}'};
  const view = {envelope: {...original.envelope}, row: {ciphertext: 'cipher', nonce: 'nonce'},
    payload: {updated_at: 'business-time', extension: [17, true, null]}};
  assertIncomingOriginal(view, original);
  for (const key of ['id', 'user', 'updated_at', 'deleted']) {
    const changed = structuredClone(view); changed.envelope[key] = 'changed';
    assert.throws(() => assertIncomingOriginal(changed, original));
  }
  for (const key of ['ciphertext', 'nonce']) {
    const changed = structuredClone(view); changed.row[key] = 'changed';
    assert.throws(() => assertIncomingOriginal(changed, original));
  }
  assert.throws(() => assertIncomingOriginal({...view, payload: {...view.payload, extension: ['17', true, null]}}, original));
  assert.throws(() => assertIncomingOriginal(view, undefined));
});

test('transaction-backed live snapshot cannot mix tables across an independent WAL commit', async () => {
  const root = await mkdtemp(join(tmpdir(), 'respire-407-wal-'));
  const path = join(root, 'synthetic.db');
  const writer = new DatabaseSync(path);
  const prepare = DatabaseSync.prototype.prepare;
  let interleaved = false;
  try {
    writer.exec('PRAGMA journal_mode=WAL; CREATE TABLE a(value INTEGER); CREATE TABLE z(value INTEGER); INSERT INTO a VALUES(1); INSERT INTO z VALUES(1)');
    DatabaseSync.prototype.prepare = function(sql, ...args) {
      if (this !== writer && !interleaved && sql === 'SELECT * FROM "z"') {
        writer.exec('BEGIN; UPDATE a SET value=2; UPDATE z SET value=2; COMMIT');
        interleaved = true;
      }
      return Reflect.apply(prepare, this, [sql, ...args]);
    };
    const snapshot = goldenSnapshot(path, {transaction: true});
    assert.equal(interleaved, true);
    assert.deepEqual(snapshot.tables.a.rows, [{value: {integer: '1'}}]);
    assert.deepEqual(snapshot.tables.z.rows, [{value: {integer: '1'}}]);
    assert.equal(Reflect.apply(prepare, writer, ['SELECT value FROM z']).get().value, 2);
  } finally {
    DatabaseSync.prototype.prepare = prepare;
    writer.close();
    await rm(root, {recursive: true, force: true});
  }
});

test('durable manifest reports exact typed SQLite changes instead of freezing or waiving queue tables', async () => {
  const root = await mkdtemp(join(tmpdir(), 'respire-407-diagnostic-'));
  const path = join(root, 'synthetic.db');
  try {
    const db = new DatabaseSync(path);
    try {
      db.exec("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT); CREATE TABLE memories(id TEXT PRIMARY KEY,content); CREATE TABLE sync_inbox(rev INTEGER,wire TEXT); INSERT INTO memories VALUES('original',17)");
      const before = goldenSnapshot(path, {transaction: true});
      db.exec("INSERT INTO sync_inbox VALUES(4,'sealed-original'); UPDATE memories SET content='17' WHERE id='original'");
      const after = goldenSnapshot(path, {transaction: true});
      assert.deepEqual(before.tables.memories.rows, [{id: 'original', content: {integer: '17'}}]);
      assert.deepEqual(after.tables.memories.rows, [{id: 'original', content: '17'}]);
      assert.deepEqual(changedTables(before, after).sort(), ['memories', 'sync_inbox']);
      assert.equal(databaseManifest(after).tables.sync_inbox.rows, 1);
      assert.deepEqual(gateValues(before), {memory_metadata_v1_enabled: null, memory_metadata_v1_mode: null});
    } finally { db.close(); }
  } finally { await rm(root, {recursive: true, force: true}); }
});
