import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {migratedDevice} from './preview-device.mjs';
import {historicalPrivacyRecord} from './preview-privacy.mjs';
import {loopbackPort} from '../../targets.mjs';
import {checkPrivacyEgress, checkPrivacySql, openPayload, richPayload, sealPayload, sha256} from './preview-privacy-source.mjs';

const account = port => ({user: 'synthetic-p409-routing', urk: randomBytes(32), token: 'synthetic-unused', addr: 'http://127.0.0.1:' + port});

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
  const known = [];
  const positive = richPayload(known, {includeUnknown: false});
  assert.equal(known.length, 45, 'All known string leaves, separate from ten unknown extension leaves');
  assert.equal(positive.payload.verification.evidence.length, 4);
  assert.equal(positive.payload.artifact.future, undefined);
  assert.equal(positive.payload.verification.future, undefined);
});

test('all three wire oracles reject a missing known verification field', () => {
  const markers = [];
  const {payload} = richPayload(markers, {includeUnknown: false});
  const urk = randomBytes(32);
  for (const path of ['/v2/push/batch', '/push/batch', '/push']) {
    const source = {urk, receipt: {id: 'synthetic-business-id', payload, routing_updated_at: '2026-01-01T00:00:00Z'}};
    const wrap = blob => path === '/v2/push/batch' ? {items: [{blob}]} : path === '/push/batch' ? {items: [blob]} : blob;
    const blob = {id: source.receipt.id, updated_at: source.receipt.routing_updated_at, ...sealPayload(JSON.stringify(payload), urk)};
    checkPrivacyEgress(path, wrap(blob), [source]);
    assert(markers.every(marker => !JSON.stringify(wrap(blob)).includes(marker)), 'Zero business canaries on every wire path');
    assert.throws(() => checkPrivacyEgress(path, wrap({...blob, updated_at: payload.updated_at}), [source]));
    assert.equal(source.receipt.actual_extended_transport, path);
    const changed = structuredClone(payload);
    delete changed.verification.method;
    assert.throws(() => checkPrivacyEgress(path, wrap({...blob, ...sealPayload(JSON.stringify(changed), urk)}), [source]));
  }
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

const old = process.env.RESPIRE_PRIVACY_359;
const preview = process.env.RESPIRE_PRIVACY_PREVIEW;
const cli = process.env.RESPIRE_PRIVACY_CLI;
for (const [kind, mode] of [['unknown', 'isolated'], ['known', 'isolated'], ['known', 'controlled_writers']]) test('native historical ' + kind + ' ' + mode + ' with fresh-scope unlock and independent binding',
  {skip: !(old && preview && cli) && 'Set RESPIRE_PRIVACY_359, RESPIRE_PRIVACY_PREVIEW and RESPIRE_PRIVACY_CLI', timeout: 180_000}, async () => {
    const evidence = process.env.RESPIRE_PRIVACY_EVIDENCE;
    const root = evidence ? join(evidence, kind + '-' + mode) : await mkdtemp(join(tmpdir(), 'respire-p409-receipt-'));
    if (evidence) await mkdir(evidence, {recursive: true});
    if (evidence) await mkdir(root);
    await mkdir(join(root, 'logs'));
    try {
      const markers = [];
      const receipt = await migratedDevice(old, preview, account(await loopbackPort()), 'synthetic-basic-tail', async (target, check, source) => {
        const original = source.original.tables.memories.rows.find(row => row.id === source.receipt.id);
        assert.notEqual(original.updated_at, source.receipt.payload.updated_at, 'Routing time must not reuse the business canary');
        assert(!markers.includes(original.updated_at));
        assert.equal(original.updated_at, source.receipt.routing_updated_at);
        await check(target);
        await historicalPrivacyRecord(target, source);
        await check(target);
        source.receipt.basic_read_control = 'HTTP 200 before and after the rich read';
        checkPrivacySql(source.databasePath, source);
        if (mode === 'controlled_writers') {
          const accepted = await target.request({method: 'POST', path: '/v1/sync/trigger', body: {}});
          assert.equal(accepted.status, 202, 'Enabled metadata must admit a bound sync worker: ' + JSON.stringify(accepted.data));
          const deadline = Date.now() + 30000;
          let operation;
          do {
            await delay(100);
            const polled = await target.request({method: 'GET', path: '/v1/operations/' + accepted.data.operation_id});
            assert.equal(polled.status, 200);
            operation = polled.data;
          } while (['pending', 'running'].includes(operation.state) && Date.now() < deadline);
          assert.equal(operation.state, 'failed', 'No sync server is started for this local admission probe');
          source.receipt.sync_admission = {status: 202, terminal: operation.state, reason: 'Owned loopback destination has no server; egress UNTESTED'};
        }
      }, root, {markers, kind, cli, mode});
      assert.equal(receipt.binding.reunlock, 'SUCCESS');
      if (kind === 'known') {
        assert.equal(markers.length, 45);
        assert.equal(receipt.rest_recovery.status, 200);
        assert.equal(receipt.enable.mode, mode);
      } else {
        assert.equal(markers.length, 55, 'All ten unknown leaves have preservation coverage');
      }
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


test('unknown historical reads require the exact nonretryable row refusal', async () => {
  const source = () => ({receipt: {id: 'synthetic-unsupported', includeUnknown: true}});
  const target = read => ({request: async request => request.method === 'GET' ? read
    : {status: 409, data: {code: 'unsupported_metadata', retryable: false}}});
  for (const read of [
    {status: 503, data: {code: 'runtime_unavailable', retryable: true}},
    {status: 409, data: {code: 'unsupported_metadata', retryable: true}},
    {status: 409, data: {code: 'another_conflict', retryable: false}},
    {status: 200, data: {}},
  ]) {
    await assert.rejects(historicalPrivacyRecord(target(read), source()));
  }
  const receipt = source();
  await historicalPrivacyRecord(target({status: 409,
    data: {code: 'unsupported_metadata', retryable: false}}), receipt);
  assert.equal(receipt.receipt.rest_recovery.coverage, 'REFUSED_UNSUPPORTED');
});
