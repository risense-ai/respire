// SYNTHETIC historical data only. The caller must stop and join its owned Runtime first.
import assert from 'node:assert/strict';
import {createCipheriv, createDecipheriv, createHash, hkdfSync, randomBytes, randomUUID} from 'node:crypto';
import {readFile, writeFile} from 'node:fs/promises';
import {DatabaseSync} from 'node:sqlite';
import {goldenSnapshot} from '../../../scripts/e2e/golden-db-upgrade.mjs';

export const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

export function richPayload(markers, {includeUnknown = true} = {}) {
  const generated = [];
  const fields = {};
  const mark = name => {
    const value = randomUUID();
    generated.push(value);
    fields[name] = value;
    return value;
  };
  const revision = name => {
    const value = 'sha256:' + randomBytes(32).toString('hex');
    generated.push(value);
    fields[name] = value;
    return value;
  };
  let tick = 0;
  const time = name => {
    const base = Date.UTC(2031, 0, 1) + ++tick * 100000;
    let value;
    do { value = new Date(base + randomBytes(2).readUInt16BE()).toISOString(); }
    while (markers.includes(value) || generated.includes(value));
    generated.push(value);
    fields[name] = value;
    return value;
  };
  const extra = name => includeUnknown ? {future: {text: mark(name + '.future.text'), null_value: null, values: [17, true]}} : {};
  const payload = {
    kind: 'context', tags: mark('tags[0]') + ',' + mark('tags[1]'), title: mark('title'),
    content: mark('content.head') + 'x'.repeat(501) + mark('content.tail'),
    user: mark('user'), computer: mark('computer'), project: mark('project'),
    created_at: time('created_at'), updated_at: time('updated_at'), emotion: 0.625,
    parent_id: mark('parent_id'), importance: 'trivial', device: mark('device'), modified_by: mark('modified_by'),
    supersedes: mark('supersedes'), superseded_by: mark('superseded_by'),
    see_also: [mark('see_also[0]'), mark('see_also[1]')], memory_contract: 1,
    summary: mark('summary'),
    source_refs: [{id: mark('source_refs[0].id'), revision: revision('source_refs[0].revision'),
      required: false, ...extra('source_refs[0]')}],
    valid_until: time('valid_until'), review_at: time('review_at'),
    artifact: {path: mark('artifact.path'), repo: mark('artifact.repo'), commit: mark('artifact.commit'),
      purpose: mark('artifact.purpose'), ...extra('artifact')},
    verification: {
      record_revision: revision('verification.record_revision'), claim: mark('verification.claim'),
      scope: {project: mark('verification.scope.project'), device: mark('verification.scope.device'),
        version: mark('verification.scope.version'), from: time('verification.scope.from'),
        until: time('verification.scope.until'), ...extra('verification.scope')},
      evidence: ['memory', 'user', 'primary', 'run'].map(kind => ({kind,
        [kind === 'memory' ? 'id' : 'locator']: mark('verification.evidence.' + kind + '.locator_or_id'),
        revision: revision('verification.evidence.' + kind + '.revision'), ...extra('verification.evidence.' + kind)})),
      method: mark('verification.method'),
      confirmed_by: {kind: 'human', id: mark('verification.confirmed_by.id'),
        event_id: mark('verification.confirmed_by.event_id'), ...extra('verification.confirmed_by')},
      confirmed_at: time('verification.confirmed_at'), ...extra('verification'),
    },
    ...extra('extensions'),
  };
  markers.push(...generated);
  return {payload, fields, constrained: {kind: 'context', importance: 'trivial',
    'verification.confirmed_by.kind': 'human', 'verification.evidence.kind': ['memory', 'user', 'primary', 'run']}};
}

// Existing history-363.mjs / Vault vector recipe, using Node's standard AES-GCM.
const dataKey = (urk, domain = 'rsrs') => hkdfSync('sha256', urk, Buffer.alloc(0), domain + ':data:v1', 32);
export function sealPayload(raw, urk) {
  const nonce = randomBytes(12);
  const cipher = createCipheriv('aes-256-gcm', dataKey(urk), nonce);
  return {nonce: nonce.toString('hex'), ciphertext: 'rsrs:v1:' +
    Buffer.concat([cipher.update(raw), cipher.final(), cipher.getAuthTag()]).toString('hex')};
}

export function openPayload(row, urk) {
  const marked = row.ciphertext.startsWith('rsrs:v1:');
  assert(marked || !row.ciphertext.startsWith('rsrs:'), 'Supported historical ciphertext namespace');
  const bytes = Buffer.from(marked ? row.ciphertext.slice(8) : row.ciphertext, 'hex');
  const decipher = createDecipheriv('aes-256-gcm', dataKey(urk, marked ? 'rsrs' : 'onememory'), Buffer.from(row.nonce, 'hex'));
  decipher.setAuthTag(bytes.subarray(-16));
  return Buffer.concat([decipher.update(bytes.subarray(0, -16)), decipher.final()]).toString('utf8');
}

export async function seedPrivacySource(path, syncAccount, markers,
  {includeUnknown, gateMode, importance = 'trivial'}) {
  assert(Buffer.isBuffer(syncAccount.urk) && syncAccount.urk.length === 32);
  const original = richPayload(markers, {includeUnknown});
  original.payload.importance = original.constrained.importance = importance;
  // The shipped wire exposes routing time; the independently encrypted business
  // timestamp remains a canary and must never be reused as this envelope value.
  const routingUpdatedAt = new Date().toISOString();
  assert(!markers.includes(routingUpdatedAt));
  const raw = JSON.stringify(original.payload);
  const id = randomUUID(); // Routing identity is deliberately outside business markers.
  const sealed = sealPayload(raw, syncAccount.urk);
  const db = new DatabaseSync(path);
  try {
    assert([0, 1].includes(db.prepare('PRAGMA user_version').get().user_version));
    // Released witness framing reused from golden-db-upgrade / seed_comprehensive.
    const witness = (domain, args) => sha256(Buffer.concat([
      Buffer.from(`rsrs:witness:${domain}:v1\0`), Buffer.from(JSON.stringify(args)),
    ]));
    db.function('rsrs_witness_source_v1', {varargs: true}, (...args) => witness('source', args));
    db.function('rsrs_witness_event_v1', {varargs: true}, (...args) => witness('event', [1, ...args]));
    const {payload: p} = original;
    const values = {id, user: syncAccount.user, ...sealed, embedding_enc: '', dirty: 1,
      kind: p.kind, tags: p.tags, title: p.title, project: p.project, computer: p.computer,
      created_at: p.created_at, updated_at: routingUpdatedAt, parent_id: p.parent_id,
      importance: p.importance, device: p.device, modified_by: p.modified_by,
      superseded_by: p.superseded_by, memory_contract: p.memory_contract, summary: p.summary,
      source_refs: JSON.stringify(p.source_refs), valid_until: p.valid_until, review_at: p.review_at,
      artifact: JSON.stringify(p.artifact), verification: JSON.stringify(p.verification)};
    // The pinned #359 binary can lack this projection; conversion hydrates it
    // from the authenticated payload. This is source-format handling, not an API adapter.
    if (!db.prepare('PRAGMA table_info(memories)').all().some(row => row.name === 'superseded_by')) {
      delete values.superseded_by;
    }
    const keys = Object.keys(values);
    db.prepare(`INSERT INTO memories(${keys.join(',')}) VALUES(${keys.map(() => '?').join(',')})`)
      .run(...Object.values(values));
    assert.equal(db.prepare('PRAGMA quick_check').get().quick_check, 'ok');
    assert.equal(db.prepare('SELECT count(*) AS n FROM sync_outbox WHERE id=? AND state=\'pending\'').get(id).n, 1);
  } finally { db.close(); }
  const receipt = {...original, id, routing_user: syncAccount.user, routing_updated_at: routingUpdatedAt, raw,
    raw_sha256: sha256(raw), source_sha256: sha256(await readFile(path)),
    synthetic: true, decision: 'HOLD', includeUnknown, gateMode,
    source_kind: includeUnknown ? 'full unknown preservation specimen' : 'full known metadata',
    field_scope: includeUnknown ? 'PRESERVATION_AND_REFUSAL' : 'KNOWN_POSITIVE',
    full_metadata_preparation: 'PREPARED',
    new_metadata_writes: 'UNTESTED', extended_sync: 'UNTESTED'};
  return {receipt, sealed, urk: syncAccount.urk, databasePath: path, original: goldenSnapshot(path)};
}

export async function checkPrivacyBackup(path, source) {
  assert.deepEqual(goldenSnapshot(path), source.original, 'Every original backup table, column and typed cell');
  source.receipt.backup_sha256 = sha256(await readFile(path));
}

export function checkPrivacyBinding(path, account) {
  const db = new DatabaseSync(path, {readOnly: true});
  try {
    const value = key => db.prepare('SELECT value FROM meta WHERE key=?').get(key)?.value;
    const receipt = JSON.parse(value('preview.store.scope.v1'));
    assert.equal(receipt.library, value('witness_library_id_v1'));
    assert.deepEqual(receipt.destination, {account: account.user, address: account.addr}, 'Persisted explicit sync binding');
    return {account: receipt.destination.account, address: receipt.destination.address, library: receipt.library};
  } finally { db.close(); }
}

export function checkPrivacySql(path, source, converted = true, {received = false, outgoing = true} = {}) {
  const {receipt: {id, payload, raw}, sealed, urk} = source;
  const db = new DatabaseSync(path, {readOnly: true});
  try {
    assert.equal(db.prepare('PRAGMA quick_check').get().quick_check, 'ok');
    const row = db.prepare('SELECT * FROM memories WHERE id=?').get(id);
    assert(row, 'Historical privacy row retained');
    if (!received) {
      assert.equal(openPayload(row, urk), raw, 'Original authenticated bytes retained');
      assert.equal(row.ciphertext, sealed.ciphertext);
      assert.equal(row.nonce, sealed.nonce);
    }
    assert.equal(row.user, source.receipt.routing_user);
    assert.equal(row.updated_at, source.receipt.routing_updated_at, 'Observable routing time');
    assert.notEqual(row.updated_at, payload.updated_at, 'Business timestamp stays separate');
    if (!received && outgoing) {
      const pending = db.prepare('SELECT * FROM sync_outbox WHERE id=? ORDER BY seq').all(id);
      assert.equal(pending.length, 1);
      assert.equal(pending[0].user, source.receipt.routing_user);
      assert.equal(pending[0].updated_at, source.receipt.routing_updated_at);
      assert.equal(openPayload(pending[0], urk), raw, 'Actual persisted outgoing ciphertext');
    }
    if (!converted) return;
    assert.equal(db.prepare('PRAGMA user_version').get().user_version, 2);
    // Explicit independent field inventory; never use Runtime serialization as the expectation.
    for (const key of ['kind', 'tags', 'title', 'content', 'computer', 'project', 'created_at', 'parent_id',
      'importance', 'device', 'modified_by', 'emotion', 'supersedes', 'superseded_by',
      'memory_contract']) {
      assert.deepEqual(row[key], payload[key], 'Persisted payload field ' + key);
    }
    assert.equal(row.payload_user, payload.user);
    assert.equal(row.payload_updated_at, payload.updated_at);
    for (const key of ['see_also', 'artifact']) {
      assert.deepEqual(JSON.parse(row[key]), payload[key], 'Persisted nested field ' + key);
    }
    for (const key of ['summary', 'valid_until', 'review_at']) {
      assert.equal(row[key], payload[key], 'Historical metadata: ' + key);
    }
    assert.deepEqual(JSON.parse(row.source_refs), payload.source_refs);
    assert.deepEqual(JSON.parse(row.verification), payload.verification);
    assert.deepEqual(JSON.parse(row.extensions), payload.future ? {future: payload.future} : {});
    assert.equal(row.content_head, payload.content.slice(0, 500));
    assert.notEqual(row.user, payload.user, 'Routing account must stay separate');
    const gates = db.prepare("SELECT key,value FROM meta WHERE key LIKE 'memory_metadata_v1_%'").all();
    assert(gates.some(({key, value}) => key === 'memory_metadata_v1_enabled' && value === '1'));
    assert(gates.some(({key, value}) => key === 'memory_metadata_v1_mode' && value === source.receipt.gateMode));
  } finally { db.close(); }
}

export function checkPrivacyEgress(path, body, sources) {
  const items = path === '/v2/push/batch' ? body.items.map(item => item.blob)
    : path === '/push/batch' ? body.items : path === '/push' ? [body] : [];
  for (const blob of items) {
    const source = sources.find(item => item.receipt.id === blob.id);
    if (!source) continue;
    assert.equal(blob.updated_at, source.receipt.routing_updated_at, 'Outgoing routing time');
    assert.deepEqual(JSON.parse(openPayload(blob, source.urk)), source.receipt.payload, 'Independent full outgoing payload');
    source.receipt.extended_sync = 'EGRESS_OBSERVED';
    source.receipt.actual_extended_transport = path;
  }
}

export async function exportPrivacySource(path, source) {
  // Explicit original export for unsupported edits / partial REST representation; contains NO keys.
  await writeFile(path, JSON.stringify(source.receipt, null, 2) + '\n', {flag: 'wx', mode: 0o600});
}
