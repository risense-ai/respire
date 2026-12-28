// Native #359 rewrites, independent SQL/payload comparison; no sync server here.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {goldenSnapshot} from '../../../scripts/e2e/golden-db-upgrade.mjs';
import {legacyDevice, migratedDevice} from './preview-device.mjs';
import {openPayload, sealPayload, seedPrivacySource, sha256} from './preview-privacy-source.mjs';

// Real referenced IDs prevent a missing-link 404 from masquerading as a safe
// metadata refusal. Clone the existing basic synthetic row while Runtime is joined.
export async function seedRewriteSource(path, account, markers, options) {
  const source = await seedPrivacySource(path, account, markers, {...options, importance: 'important'});
  const p = source.receipt.payload;
  const ids = new Set([p.parent_id, p.supersedes, p.superseded_by, ...p.see_also,
    ...p.source_refs.map(ref => ref.id), ...p.verification.evidence.filter(ref => ref.kind === 'memory').map(ref => ref.id)]);
  const db = new DatabaseSync(path);
  try {
    const witness = (domain, args) => sha256(Buffer.concat([
      Buffer.from(`rsrs:witness:${domain}:v1\0`), Buffer.from(JSON.stringify(args)),
    ]));
    db.function('rsrs_witness_source_v1', {varargs: true}, (...args) => witness('source', args));
    db.function('rsrs_witness_event_v1', {varargs: true}, (...args) => witness('event', [1, ...args]));
    const row = db.prepare('SELECT * FROM memories WHERE id<>? ORDER BY id LIMIT 1').get(source.receipt.id);
    assert(row, 'Owned historical basic control exists');
    const fields = Object.keys(row);
    const insert = db.prepare(`INSERT INTO memories(${fields.join(',')}) VALUES(${fields.map(() => '?').join(',')})`);
    for (const id of ids) {
      const anchor = {...row, id, ...sealPayload(openPayload(row, account.urk), account.urk)};
      insert.run(...fields.map(key => anchor[key]));
    }
  } finally { db.close(); }
  source.original = goldenSnapshot(path);
  source.receipt.source_sha256 = sha256(await readFile(path));
  return source;
}

export function readRewrite(path, id, urk) {
  return readRewriteSnapshot(goldenSnapshot(path), id, urk);
}

export function readRewriteSnapshot(database, id, urk) {
  const cells = database.tables.memories.rows.find(item => item.id === id);
  assert(cells, 'Rich record must exist in the receiving store');
  // Golden keeps INTEGER storage classes explicit; expose only the safe numeric
  // payload/flag values here while retaining its full typed database for refusal.
  const row = Object.fromEntries(Object.entries(cells).map(([key, value]) => {
    if (value && typeof value === 'object' && Object.hasOwn(value, 'integer')) {
      const integer = Number(value.integer);
      assert(Number.isSafeInteger(integer));
      return [key, integer];
    }
    return [key, value];
  }));
  const envelope = {...Object.fromEntries(['id', 'user', 'updated_at'].map(key => [key, row[key]])), deleted: row.deleted === 1};
  if (row.content == null) {
    const raw = openPayload(row, urk);
    return {database, row, envelope, raw, payload: JSON.parse(raw)};
  }
  const payload = Object.fromEntries(['kind', 'tags', 'title', 'content', 'computer', 'project', 'created_at',
    'parent_id', 'importance', 'device', 'modified_by', 'emotion', 'supersedes', 'superseded_by',
    'memory_contract', 'summary', 'valid_until', 'review_at'].map(key => [key, row[key]]));
  Object.assign(payload, {user: row.payload_user, updated_at: row.payload_updated_at});
  for (const key of ['see_also', 'source_refs', 'artifact', 'verification']) payload[key] = JSON.parse(row[key]);
  Object.assign(payload, JSON.parse(row.extensions));
  return {database, row, envelope, payload};
}

export function assertRewrite(before, after, patch, author) {
  assert(Object.keys(patch).every(key => ['title', 'parent_id'].includes(key)));
  assert.deepEqual(after.envelope.id, before.envelope.id);
  assert.deepEqual(after.envelope.user, before.envelope.user);
  assert.deepEqual(after.envelope.deleted, before.envelope.deleted);
  assert(Date.parse(after.envelope.updated_at) > Date.parse(before.envelope.updated_at), 'Shipped edit stamp advances');
  assert.equal(after.payload.updated_at, after.envelope.updated_at, 'Explicit edit authors a new business timestamp');
  assert.deepEqual(after.payload, {...before.payload, ...patch, updated_at: after.envelope.updated_at, modified_by: author},
    'Every unrelated field, presence, type, nested value and extension must survive the old rewrite');
}

export function assertRefusal(reply, before, after) {
  assert([400, 409].includes(reply.status), 'Only a semantic refusal is acceptable, never a missing link/owner/route: ' + JSON.stringify(reply));
  assert.equal(reply.data?.retryable, false);
  assert(['invalid_metadata', 'invalid_request', 'unsupported_metadata'].includes(reply.data?.code),
    'A disabled/default gate is not a rich-record compatibility refusal');
  assert.deepEqual(after.database, before.database, 'Refusal must preserve every original table and typed cell');
  assert.equal(after.raw, before.raw, 'Complete authenticated original remains recoverable');
}

export async function rewriteOnOld(target, source, parent, capture, label, observe) {
  const control = await target.request({method: 'GET', path: '/v1/memories/' + parent});
  assert.equal(control.status, 200);
  const author = readRewrite(source.databasePath, parent, source.urk).payload.modified_by;
  assert.equal(typeof author, 'string', 'Independently observed frozen writer author, including an explicitly empty device tag');
  const path = '/v1/memories/' + source.receipt.id;
  const results = [];
  for (const patch of [{title: randomUUID()}, {parent_id: parent}]) {
    const before = readRewrite(source.databasePath, source.receipt.id, source.urk);
    const original = {envelope: before.envelope, payload_json: before.raw, sha256: sha256(before.raw)};
    // Visible immutable original precedes the actual request. A refused write
    // must additionally retain that exact original in the product database.
    const exportPath = join(capture, label + '-' + results.length + '-original.json');
    await writeFile(exportPath, JSON.stringify(original, null, 2) + '\n', {flag: 'wx'});
    const reply = await target.request({method: 'PATCH', path, body: patch});
    const after = readRewrite(source.databasePath, source.receipt.id, source.urk);
    if (reply.status === 200) {
      assertRewrite(before, after, patch, author);
      results.push({patch, status: reply.status, decision: 'EXACT_REWRITE', payload: after.payload,
        envelope: after.envelope, original: exportPath});
    } else {
      assertRefusal(reply, before, after);
      results.push({patch, status: reply.status, error: reply.data, decision: 'REFUSED_WITH_ORIGINAL',
        payload: before.payload, envelope: before.envelope, original: exportPath});
    }
    await observe(results.at(-1));
  }
  return results;
}

export async function localOldRewrite(old, preview, account, cli, kind, capture) {
  return legacyDevice(old, preview, account, 'synthetic-407-basic-tail', async (target, check, source, parent) => {
    // A live successful control distinguishes unknown-row refusal from a global
    // metadata/default gate or an unusable Runtime.
    const control = await target.request({method: 'PATCH', path: '/v1/memories/' + parent, body: {title: 'synthetic-407-control'}});
    assert.equal(control.status, 200);
    await check(target);
    const before = readRewrite(source.databasePath, source.receipt.id, source.urk);
    assert.deepEqual(before.payload, source.receipt.payload);
    source.receipt.old_rewrites = await rewriteOnOld(target, source, parent, capture, kind, async () => {});
    await check(target);
    source.receipt.old_only_service = 'LOCAL_CONTROL_ONLY; server old-only service is separate';
  }, capture, {markers: [], cli, kind, mode: 'controlled_writers', seed: seedRewriteSource});
}

// Invoked only by the existing three-mode relay, using its unchanged server and
// sync operation helper. It never creates, launches or configures a server.
export async function mixedOldRewrite(old, preview, account, cli, kind, capture, sync) {
  const participants = [];
  // #407's live references are also public routing row IDs. Their marker field
  // map is for exact compatibility comparisons, not #409 privacy qualification.
  const options = {markers: [], cli, kind, mode: 'controlled_writers', participants, seed: seedRewriteSource};
  return migratedDevice(old, preview, account, 'synthetic-407-new-tail', async (candidate, check, newer) => {
    const oldReceipt = await legacyDevice(old, preview, account, 'synthetic-407-old-tail', async (writer, oldCheck, older, parent) => {
      // Each source is exported before any hop. Both origins use the same full
      // comparator; a transport/metadata failure is FAIL, never expected loss.
      for (const [label, source, sender, receiver] of [
        ['old-to-new', older, writer, candidate], ['new-to-old', newer, candidate, writer],
      ]) {
        await sync(sender);
        await sync(receiver);
        const oldView = {...source, databasePath: older.databasePath};
        assert.deepEqual(readRewrite(oldView.databasePath, source.receipt.id, source.urk).payload, source.receipt.payload,
          'Frozen client receives the entire source before editing');
        assert.deepEqual(readRewrite(newer.databasePath, source.receipt.id, source.urk).payload, source.receipt.payload,
          'Preview receives the entire source before editing');
        const results = await rewriteOnOld(writer, oldView, parent, capture, kind + '-' + label + '-' + source.receipt.id,
          async expected => {
            if (kind === 'known') assert.equal(expected.decision, 'EXACT_REWRITE', 'Known cohort requires actual successful native rewrites');
            await sync(writer);
            await sync(candidate);
            const received = readRewrite(newer.databasePath, source.receipt.id, source.urk);
            assert.deepEqual(received.payload, expected.payload, 'Each old title/reparent result returns completely to Preview');
            assert.deepEqual(received.envelope, expected.envelope, 'Each routing value remains independent');
          });
        source.receipt[label] = results;
      }
      await check(candidate);
      await oldCheck(writer);
      // The legacy helper owns the final cold reopen/full-state comparison.
    }, capture, options);
    newer.receipt.legacy_peer = oldReceipt;
  }, capture, options);
}
