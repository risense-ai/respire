import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import {copyFile, mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {test} from 'node:test';
import {migratedDevice} from './preview-device.mjs';
import {historicalPrivacyRecord} from './preview-privacy.mjs';
import {loopbackPort} from '../../targets.mjs';
import {checkPrivacySql, openPayload, richPayload, sealPayload, seedPrivacySource, sha256} from './preview-privacy-source.mjs';

const golden = new URL('./respire-1x-synthetic.db', import.meta.url);
const account = (port = 65534) => ({user: 'synthetic-p409-routing', urk: randomBytes(32), token: 'synthetic-unused', addr: 'http://127.0.0.1:' + port});

test('rich marker inventory covers every unconstrained string leaf, including all evidence variants', () => {
  const markers = [];
  const {payload, fields} = richPayload(markers);
  assert.equal(markers.length, new Set(markers).size);
  assert.equal(markers.length, Object.keys(fields).length);
  const constrained = new Set(['context', 'trivial', 'human', 'memory', 'user', 'primary', 'run']);
  function visit(value) {
    if (typeof value === 'string' && !constrained.has(value)) {
      assert(markers.some(marker => value.includes(marker)), 'String leaf needs a business canary');
    } else if (value && typeof value === 'object') Object.values(value).forEach(visit);
  }
  visit(payload);
  assert(payload.content.indexOf(fields['content.tail']) > 500);
  assert.deepEqual(payload.verification.evidence.map(item => item.kind), ['memory', 'user', 'primary', 'run']);
  assert.equal(markers.length, 55);
});

test('independent AES reader matches the pinned rsrs v4 vector, rejects wrong keys and tampering', async () => {
  const bytes = await readFile(new URL('../crypto/vault-v1-v4.json', import.meta.url));
  assert.equal(sha256(bytes), 'e7b82d4180c32960149f6a2ea1ca41f09e52b76d754f63bec6da7d242fec1e92');
  const vector = JSON.parse(bytes).vectors.find(v => v.domain === 'rsrs' && v.version === 4);
  const urk = Buffer.from(vector.expected_urk_hex, 'hex');
  assert.equal(openPayload({ciphertext: vector.data.ciphertext, nonce: vector.data.nonce_hex}, urk), vector.data.expected_utf8);
  const row = sealPayload('synthetic round trip', urk);
  assert.equal(openPayload(row, urk), 'synthetic round trip');
  assert.throws(() => openPayload(row, randomBytes(32)));
  const last = Number.parseInt(row.ciphertext.slice(-2), 16) ^ 1;
  assert.throws(() => openPayload({...row, ciphertext: row.ciphertext.slice(0, -2) + last.toString(16).padStart(2, '0')}, urk));
});

test('stock SQLite source keeps real witness/outbox capture; ciphertext corruption fails the oracle', async () => {
  const root = await mkdtemp(join(tmpdir(), 'respire-p409-source-'));
  try {
    const bytes = await readFile(golden);
    assert.equal(sha256(bytes), 'a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d');
    const path = join(root, 'source.db');
    await copyFile(golden, path);
    await assert.rejects(seedPrivacySource(path, account(), [], {artifactHistory: false}), /memory_metadata_v1_disabled/);
    const refused = new DatabaseSync(path, {readOnly: true});
    try {
      assert.equal(refused.prepare('SELECT count(*) AS n FROM memories').get().n, 0);
      assert.equal(refused.prepare('SELECT count(*) AS n FROM sync_outbox').get().n, 0);
    } finally { refused.close(); }
    const source = await seedPrivacySource(path, account(), []);
    checkPrivacySql(path, source, false);
    const db = new DatabaseSync(path);
    try {
      assert.equal(db.prepare('SELECT count(*) AS n FROM entry_audit').get().n, 1);
      db.prepare("UPDATE sync_outbox SET ciphertext='rsrs:v1:00' WHERE id=?").run(source.receipt.id);
    } finally { db.close(); }
    assert.throws(() => checkPrivacySql(path, source, false));
  } finally { await rm(root, {recursive: true, force: true, maxRetries: 3}); }
});

const old = process.env.RESPIRE_PRIVACY_359;
const preview = process.env.RESPIRE_PRIVACY_PREVIEW;
test('native stopped #359 artifact source converts retained fields and retains the default metadata sync refusal',
  {skip: !(old && preview) && 'Set RESPIRE_PRIVACY_359 and RESPIRE_PRIVACY_PREVIEW', timeout: 120_000}, async () => {
    const evidence = process.env.RESPIRE_PRIVACY_EVIDENCE;
    const root = evidence ?? await mkdtemp(join(tmpdir(), 'respire-p409-receipt-'));
    if (evidence) await mkdir(root);
    await mkdir(join(root, 'logs'));
    try {
      const markers = [];
      const receipt = await migratedDevice(old, preview, account(await loopbackPort()), 'synthetic-basic-tail', async (target, check, source) => {
        await check(target);
        await historicalPrivacyRecord(target, source);
      }, root, markers);
      assert.equal(receipt.extended_sync, 'UNTESTED');
      assert.equal(receipt.raw_sha256, sha256(receipt.raw));
      const exported = JSON.parse(await readFile(join(root, 'privacy-source-' + receipt.id + '.json'), 'utf8'));
      assert.equal(exported.raw, receipt.raw, 'Visible original export precedes unsupported REST recovery');
      assert(!Object.hasOwn(exported, 'urk'));
      receipt.binaries = {old: sha256(await readFile(old)), preview: sha256(await readFile(preview))};
      await writeFile(join(root, 'receipt.json'), JSON.stringify(receipt, null, 2) + '\n', {flag: 'wx'});
      console.log('SYNTHETIC source SHA-256:', receipt.source_sha256, 'payload SHA-256:', receipt.raw_sha256);
      console.log('Runtime SHA-256:', JSON.stringify(receipt.binaries));
    } finally { if (!evidence) await rm(root, {recursive: true, force: true, maxRetries: 3}); }
  });
