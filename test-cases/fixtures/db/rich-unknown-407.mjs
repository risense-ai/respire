// Unknown compatibility probes are separate from the supported known cohort.
import assert from 'node:assert/strict';
import {appendFile, readFile, writeFile} from 'node:fs/promises';
import {randomUUID} from 'node:crypto';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {legacyDevice, migratedDevice} from './preview-device.mjs';
import {openPayload, sha256} from './preview-privacy-source.mjs';
import {readRewrite, rewriteOnOld, seedRewriteSource} from './rich-rewrite-407.mjs';

export async function syncTerminal(target) {
  const accepted = await target.request({method: 'POST', path: '/v1/sync/trigger', body: {}});
  assert.equal(accepted.status, 202, JSON.stringify(accepted));
  const path = '/v1/operations/' + accepted.data.operation_id;
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const {status, data} = await target.request({method: 'GET', path});
    assert.equal(status, 200);
    if (['completed', 'failed'].includes(data.state)) return data;
    assert(['pending', 'running'].includes(data.state), JSON.stringify(data));
    await delay(100);
  }
  assert.fail('Sync timed out');
}

export function assertUnknownBlocked(operation, status, before, after, incoming) {
  assert.equal(operation.state, 'failed');
  assert.equal(operation.error?.code, 'operation_failed');
  assert.equal(operation.error?.retryable, false);
  assert.equal(status.status, 200);
  assert.equal(status.data.remote_configured, true);
  assert.equal(status.data.state, 'error');
  assert(['unsupported_metadata: unknown metadata fields',
    'invalid payload metadata: unsupported_metadata: unknown metadata fields'].includes(status.data.error),
  'Only the exact released unknown-metadata cause, with its V1 payload context, is accepted');
  const original = before.database.tables.memories;
  const current = after.database.tables.memories;
  assert.deepEqual(current.columns, original.columns);
  if (before.row) assert.deepEqual({...after.row, dirty: before.row.dirty}, before.row,
    'The probe original retains every business cell; dirty cleanup needs independent acknowledgement below');
  for (const row of original.rows) {
    const retained = current.rows.find(value => value.id === row.id);
    assert(retained, 'No original memory may disappear');
    if (JSON.stringify(row.dirty) !== JSON.stringify(retained.dirty)) {
      assert.deepEqual(row.dirty, {integer: '1'});
      assert.deepEqual(retained.dirty, {integer: '0'}, 'Only independently acknowledged cleanup may change dirty');
      const acknowledged = incoming?.acknowledged.find(blob => blob.id === row.id);
      assert(acknowledged, 'Cleanup requires independent post-attempt server presence');
      for (const key of ['id', 'user', 'updated_at', 'ciphertext', 'nonce']) assert.equal(acknowledged[key], row[key]);
      assert.equal(acknowledged.deleted, row.deleted.integer === '1');
    }
    assert.deepEqual({...retained, dirty: row.dirty}, row, 'Every original business cell/type remains exact');
  }
  for (const row of current.rows.filter(row => !original.rows.some(value => value.id === row.id))) {
    const expected = incoming?.remote.find(value => value.id === row.id);
    assert(expected, 'New rows require an independent pre-attempt server original');
    const decoded = JSON.parse(openPayload(expected, incoming.urk));
    // Released basic V1 JSON omits these defaults; Preview's structured reader
    // exposes them. Supplied fields (including every unknown field) override
    // defaults and remain subject to full equality. Rich specimens supply all.
    const defaults = {supersedes: '', superseded_by: '', see_also: [], memory_contract: 0,
      summary: null, source_refs: [], valid_until: null, review_at: null, artifact: null, verification: null};
    assert.deepEqual(incoming.payloads[row.id], row.content == null ? decoded : {...defaults, ...decoded},
      'Newly received full payload matches independent server ciphertext');
    for (const key of ['id', 'user', 'updated_at']) assert.equal(row[key], expected[key]);
    assert.deepEqual(row.deleted, {integer: expected.deleted ? '1' : '0'});
    // A newly received structured V1 record has authoritative plaintext and no
    // legacy cipher cache. An encrypted row must retain the exact wire bytes.
    if (row.content == null || row.ciphertext !== '') {
      for (const key of ['nonce', 'ciphertext']) assert.equal(row[key], expected[key]);
    } else assert.equal(row.nonce, '');
  }
  assert.equal(after.raw, before.raw);
  assert.deepEqual(after.payload, before.payload);
}

export function historicalBlob(source) {
  const r = source.receipt;
  assert.equal(sha256(r.raw), r.raw_sha256);
  assert.deepEqual(JSON.parse(openPayload(source.sealed, source.urk)), r.payload);
  return {id: r.id, ...source.sealed, embedding_enc: '', updated_at: r.routing_updated_at, deleted: false};
}

export function assertOriginalExport(envelope, source) {
  assert.equal(envelope.command, 'sync-history');
  assert.equal(envelope.summary.complete_export, true);
  const original = envelope.details.find(row => row.record?.id === source.receipt.id);
  assert(original, 'Product export must contain the complete unsupported original');
  assert(original.reason === 'incoming_compatibility_field_loss' || original.entry_unavailable === true,
    'Export must visibly identify compatibility refusal or an unavailable typed entry');
  assert.deepEqual(original.record, {id: source.receipt.id, user: source.receipt.routing_user,
    updated_at: source.receipt.routing_updated_at, deleted: false, payload_json: source.receipt.raw});
  assert.equal(sha256(original.record.payload_json), source.receipt.raw_sha256);
}

async function exportCompatibilityOriginal(target, source, capture) {
  const health = await target.request({method: 'GET', path: '/v1/health'});
  assert.equal(health.status, 200);
  const {account_id, instance_id, generation} = health.data;
  const command = args => target.request({method: 'POST', path: '/rpc', body: {v: 1, id: randomUUID(),
    method: 'cli.exec', args: ['--json', ...args], scope: {account_id, instance_id, generation}}});
  // Use the existing native owner CLI surface. The scoped REST conflict view
  // intentionally does not accept the ordinary discovery bearer.
  const conflicts = await command(['sync-conflicts', '--id', source.receipt.id]);
  const result = await command(['sync-history', '--local-conflicts', '--id', source.receipt.id]);
  const history = await command(['sync-history', '--id', source.receipt.id]);
  const path = join(capture, 'product-original-' + source.receipt.id + '.json');
  await writeFile(path, JSON.stringify({conflicts, result, history}, null, 2) + '\n', {flag: 'wx', mode: 0o600});
  assert.equal(conflicts.status, 200);
  assert.equal(conflicts.data.envelope?.command, 'sync-conflicts');
  assert.equal(result.status, 200);
  const reopened = JSON.parse(await readFile(path, 'utf8'));
  const conflict = conflicts.data.envelope.summary.count > 0;
  assert.equal(history.status, 200);
  assertOriginalExport(conflict ? reopened.result.data.envelope : reopened.history.data.envelope, source);
  return {classification: conflict ? 'VISIBLE_COMPATIBILITY_CONFLICT; EXACT_PRODUCT_EXPORT'
    : 'VISIBLE_OPAQUE_HISTORY; EXACT_PRODUCT_EXPORT; NOT_AN_ACTIVE_ROW', conflicts: conflicts.data.envelope.summary.count, path,
    sha256: sha256(await readFile(path)), payload_sha256: source.receipt.raw_sha256};
}

// Existing V1 PushReq/PullReply framing (app/src/transport/remote.rs). The server
// accepts encrypted historical data independently of native metadata admission.
// This is explicitly a SYNTHETIC HISTORICAL WIRE SEED, never a native write.
function historicalClient(account, origin, capture) {
  return async (path, body) => {
    const bytes = body ? Buffer.from(JSON.stringify(body)) : Buffer.alloc(0);
    await appendFile(join(capture, 'http', 'sync.jsonl'), JSON.stringify({
      actor: 'SYNTHETIC_HISTORICAL_WIRE_SEED', method: body ? 'POST' : 'GET', path,
      encoding: 'identity', body_base64: bytes.toString('base64'),
    }) + '\n');
    const reply = await fetch(origin + path, {method: body ? 'POST' : 'GET', redirect: 'error',
      signal: AbortSignal.timeout(15000), headers: {authorization: 'Bearer ' + account.token,
        'content-type': 'application/json'}, body: body ? bytes : undefined});
    assert.equal(reply.status, 200);
    return reply.json();
  };
}

async function historicalWire(source, account, origin, capture) {
  const blob = historicalBlob(source);
  const call = historicalClient(account, origin, capture);
  const existing = (await call('/pull')).blobs.find(row => row.id === blob.id);
  if (!existing) assert.equal((await call('/push', blob)).replaced, true);
  const verify = async () => {
    const stored = (await call('/pull')).blobs.find(row => row.id === blob.id);
    assert(stored, 'Actual owned server retains historical source');
    for (const key of Object.keys(blob)) assert.deepEqual(stored[key], blob[key]);
    assert.equal(openPayload(stored, source.urk), source.receipt.raw);
    return {wire_sha256: sha256(JSON.stringify(blob)), raw_sha256: sha256(openPayload(stored, source.urk)),
      provenance: existing ? 'EXISTING NATIVE SYNC; INDEPENDENT WIRE READBACK'
        : 'SYNTHETIC_HISTORICAL_WIRE_SEED; NOT A NATIVE WRITE'};
  };
  await verify();
  return {verify, beforeSeed: {present: Boolean(existing), id: blob.id}};
}

export async function probeUnknownRewrite(old, preview, account, cli, direction, capture, origin, sync) {
  assert(['unknown-old-to-new', 'unknown-new-to-old'].includes(direction));
  const oldOrigin = direction === 'unknown-old-to-new';
  const sourceDevice = oldOrigin ? legacyDevice : migratedDevice;
  const receiverDevice = oldOrigin ? migratedDevice : legacyDevice;
  const participants = [];
  const options = kind => ({markers: [], cli, kind, mode: 'controlled_writers', participants, seed: seedRewriteSource});
  return sourceDevice(old, preview, account, 'synthetic-407-unknown-origin', async (sender, check, source, parent) => {
    const receipt = source.receipt;
    receipt.qualification = 'HOLD';
    receipt.direction = direction;
    receipt.transport = 'UNTESTED';
    // Source export is immutable and precedes all probes; independent server
    // readback below proves the complete original remains recoverable remotely.
    receipt.receiver = await receiverDevice(old, preview, account, 'synthetic-407-known-neighbor',
      async (receiver, checkNeighbor, neighbor, neighborParent) => {
        await sync(receiver);
        await checkNeighbor(receiver);
        const known = readRewrite(neighbor.databasePath, neighbor.receipt.id, neighbor.urk);
        assert.deepEqual(known.payload, neighbor.receipt.payload, 'Healthy known neighbor remains complete after sync');
        const call = historicalClient(account, origin, capture);
        const oracle = async (view, before, operation, status, after, remote) => {
          const payloads = Object.fromEntries(after.database.tables.memories.rows
            .filter(row => !before.database.tables.memories.rows.some(value => value.id === row.id))
            .map(row => [row.id, readRewrite(view.databasePath, row.id, view.urk).payload]));
          const acknowledged = (await call('/pull')).blobs;
          assertUnknownBlocked(operation, status, before, after, {remote, acknowledged, payloads, urk: view.urk});
        };
        const before = readRewrite(source.databasePath, receipt.id, source.urk);
        const remoteBeforeSend = (await call('/pull')).blobs;
        const operation = await syncTerminal(sender);
        const status = await sender.request({method: 'GET', path: '/v1/sync/status'});
        const after = readRewrite(source.databasePath, receipt.id, source.urk);
        if (operation.state === 'failed') {
          await oracle(source, before, operation, status, after, remoteBeforeSend);
          receipt.outbound = {classification: 'BASELINE_UNSUPPORTED; DELIVERY_UNCHECKED', operation, status};
        } else {
          assert.deepEqual(after.payload, receipt.payload);
          assert.deepEqual(after.envelope, before.envelope, 'Successful source sync preserves independent routing');
          receipt.outbound = {classification: 'NATIVE_SYNC_COMPLETED', operation, status};
        }
        await check(sender);
        if (oldOrigin) receipt.old_rewrites = await rewriteOnOld(sender, source, parent, capture,
          direction + '-' + receipt.id, async () => {});
        const wire = await historicalWire(source, account, origin, capture);
        receipt.outbound.delivery_before_seed = wire.beforeSeed;
        receipt.outbound.classification = operation.state === 'failed'
          ? 'BASELINE_UNSUPPORTED; ' + (wire.beforeSeed.present ? 'REMOTE_PRESENT' : 'REMOTE_ABSENT_BEFORE_SYNTHETIC_SEED')
          : 'NATIVE_SYNC_COMPLETED; ' + (wire.beforeSeed.present ? 'REMOTE_PRESENT' : 'REMOTE_ABSENT_BEFORE_SYNTHETIC_SEED');
        const remoteBeforeReceive = (await call('/pull')).blobs;
        const attempt = await syncTerminal(receiver);
        const live = await receiver.request({method: 'GET', path: '/v1/sync/status'});
        const current = readRewrite(neighbor.databasePath, neighbor.receipt.id, neighbor.urk);
        const present = current.database.tables.memories.rows.some(row => row.id === receipt.id);
        if (attempt.state === 'failed') {
          await oracle(neighbor, known, attempt, live, current, remoteBeforeReceive);
          neighbor.receipt.unknown_pull = {classification: present ? 'SYNC_FAILED; FULL_UNKNOWN_RETAINED'
            : 'SYNC_FAILED; UNKNOWN_NOT_RECEIVED; ORIGINALS_PRESERVED', attempt, live};
        } else {
          if (!present) {
            const recovery = await exportCompatibilityOriginal(receiver, source, capture);
            neighbor.receipt.unknown_pull = {classification: recovery.classification, attempt, live, export: recovery};
          }
          else neighbor.receipt.unknown_pull = {classification: 'RECEIVED_FULL_SQL', attempt, live};
        }
        if (present) {
          const retained = readRewrite(neighbor.databasePath, receipt.id, source.urk);
          assert.deepEqual(retained.payload, receipt.payload);
          assert.deepEqual(retained.envelope, {id: receipt.id, user: receipt.routing_user,
            updated_at: receipt.routing_updated_at, deleted: false}, 'Failed or completed receive retains complete independent routing');
          if (!oldOrigin) neighbor.receipt.old_rewrites = await rewriteOnOld(receiver,
            {...source, databasePath: neighbor.databasePath}, neighborParent, capture,
            direction + '-' + receipt.id, async () => {});
        }
        if (!oldOrigin && !present) neighbor.receipt.old_rewrite_coverage = 'UNTESTED; native receive refused before an old edit was possible';
        await checkNeighbor(receiver);
        // A usable same-store writer is a separate control from failed sync.
        if (!oldOrigin) assert.equal((await receiver.request({method: 'PATCH',
          path: '/v1/memories/' + neighborParent, body: {title: 'synthetic-407-healthy-neighbor'}})).status, 200);
        neighbor.receipt.recoverable_server_original = await wire.verify();
        await writeFile(join(capture, 'unknown-probe-' + receipt.id + '.json'),
          JSON.stringify({source: receipt.id, outbound: receipt.outbound, receiver: neighbor.receipt}, null, 2) + '\n', {flag: 'wx'});
      }, capture, options('known'));
  }, capture, options('unknown'));
}
