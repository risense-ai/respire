// Opt-in diagnosis only; failed transport is never qualification PASS.
import assert from 'node:assert/strict';
import {mkdir, readFile, writeFile, appendFile} from 'node:fs/promises';
import {join} from 'node:path';
import {withRuntime} from '../../targets.mjs';
import {goldenSnapshot} from '../../../scripts/e2e/golden-db-upgrade.mjs';
import {legacyDevice, metadataReceiver, migratedDevice} from './preview-device.mjs';
import {seedRewriteSource, readRewriteSnapshot} from './rich-rewrite-407.mjs';
import {openPayload, sha256} from './preview-privacy-source.mjs';
import {syncTerminal} from './rich-unknown-407.mjs';

export function responseEvidence(request_id, context, origin, status, bytes) {
  assert(['server', 'emulated_404', 'proxy_error'].includes(origin));
  return {request_id, context, origin, status, body_base64: bytes.toString('base64'), sha256: sha256(bytes)};
}

export function databaseManifest(snapshot) {
  return {version: snapshot.version, schema_sha256: sha256(JSON.stringify(snapshot.schema)),
    tables: Object.fromEntries(Object.entries(snapshot.tables).map(([name, table]) =>
      [name, {rows: table.rows.length, sha256: sha256(JSON.stringify(table))}]))};
}

export function changedTables(before, after) {
  const left = databaseManifest(before), right = databaseManifest(after);
  return [...new Set([...Object.keys(left.tables), ...Object.keys(right.tables)])]
    .filter(name => JSON.stringify(left.tables[name]) !== JSON.stringify(right.tables[name]));
}

export function gateValues(snapshot) {
  return Object.fromEntries(['memory_metadata_v1_enabled', 'memory_metadata_v1_mode'].map(key =>
    [key, snapshot.tables.meta.rows.find(row => row.key === key)?.value ?? null]));
}

export function assertDefaultGate(before, after) {
  assert([null, '0'].includes(before.memory_metadata_v1_enabled));
  assert([null, 'isolated'].includes(before.memory_metadata_v1_mode));
  assert.deepEqual(after, before, 'Receiver gate must stay default/off');
}

export function assertControlledGate(before, after) {
  assert.deepEqual(before, {memory_metadata_v1_enabled: '1', memory_metadata_v1_mode: 'controlled_writers'});
  assert.deepEqual(after, before, 'Supported receiver gate must stay enabled in controlled_writers mode');
}

export function assertOriginalMemories(before, after) {
  assert.deepEqual(after.columns, before.columns);
  for (const row of before.rows) {
    assert.deepEqual(after.rows.find(value => value.id === row.id), row, 'Every original business cell survives exactly');
  }
}

export function assertIncomingOriginal(view, original) {
  assert(original, 'Newly received row requires an independent pre-attempt server original');
  assert.deepEqual(view.envelope, original.envelope, 'All routing values and deletion stay exact');
  assert.deepEqual(view.payload, JSON.parse(original.payload_json), 'Complete authenticated payload and types');
  assert.equal(view.row.ciphertext, original.ciphertext);
  assert.equal(view.row.nonce, original.nonce);
}

export async function collectGatePair(run) {
  const results = [];
  for (const writer_origin of ['old', 'preview']) {
    try { results.push(await run(writer_origin)); }
    catch (error) { results.push({writer_origin, qualification: 'HOLD', decision: 'HARNESS_FAILED', error: error.message}); }
  }
  return results;
}

export async function sameAccountGate(old, preview, account, metadataCli, capture, transport, writer_origin, phase, responses,
  receiverPolicy = 'default_off') {
  assert(['default_off', 'controlled_writers'].includes(receiverPolicy));
  const cell = transport.replaceAll('/', '-') + '-' + writer_origin;
  const directory = join(capture, 'same-account' + cell);
  await mkdir(directory);
  await mkdir(join(directory, 'logs'));
  const receipt = {cell, writer_origin, transport, qualification: 'HOLD', decision: 'INCOMPLETE',
    account: account.user, same_account: true, receiver_gate: receiverPolicy === 'default_off'
      ? 'DEFAULT_OFF; NEVER ENABLED' : 'SUPPORTED_NATIVE_CONTROLLED_WRITERS; OPERATOR_ATTESTATION_ONLY', artifacts: {}};
  const save = async (name, value) => {
    const bytes = JSON.stringify(value, null, 2) + '\n';
    const path = join(directory, name + '.json');
    await writeFile(path, bytes, {flag: 'wx'});
    receipt.artifacts[name] = {path, sha256: sha256(bytes)};
  };
  try {
    receipt.binaries = Object.fromEntries(await Promise.all([['old', old], ['preview', preview], ['pre_cutover_metadata_cli', metadataCli]]
      .map(async ([name, path]) => [name, {path, sha256: sha256(await readFile(path))}])));
    const device = writer_origin === 'old' ? legacyDevice : migratedDevice;
    receipt.metadata_enable_stage = 'OLD_RUNTIME_BEFORE_CONVERSION; EXPLICIT_CLI; NO_FALLBACK';
    const participants = receiverPolicy === 'controlled_writers' ? [] : undefined;
    const options = {markers: [], cli: metadataCli, kind: 'known', mode: 'controlled_writers', seed: seedRewriteSource, participants};
    phase({cell, phase: 'writer_prepare'});
    await device(old, preview, account, 'synthetic-407-same-account-tail', async (writer, check, source) => {
      await save('source', source.receipt);
      assert.equal(source.receipt.enable.cli_sha256, receipt.binaries.pre_cutover_metadata_cli.sha256);
      assert.equal(source.receipt.enable.runtime_sha256, receipt.binaries.old.sha256);
      phase({cell, phase: 'writer_sync'});
      receipt.writer_operation = await syncTerminal(writer);
      receipt.writer_status = await writer.request({method: 'GET', path: '/v1/sync/status'});
      await save('writer-sync', {operation: receipt.writer_operation, status: receipt.writer_status});
      assert.equal(receipt.writer_operation.state, 'completed', 'Producer sync must actually complete');
      assert(responses().some(event => event.context?.cell === cell && event.context.phase === 'writer_sync'
        && event.path === transport && event.origin === 'server' && event.status >= 200 && event.status < 300),
      'Each producer must use the selected native transport');
      await check(writer);
      phase({cell, phase: 'server_original'});
      const address = new URL(account.addr);
      assert.equal(address.protocol, 'http:');
      assert.equal(address.hostname, '127.0.0.1');
      const reply = await fetch(new URL('/pull', address), {redirect: 'error', signal: AbortSignal.timeout(15000),
        headers: {authorization: 'Bearer ' + account.token}});
      const bytes = Buffer.from(await reply.arrayBuffer());
      await save('server-original-response', {status: reply.status, body_base64: bytes.toString('base64'), sha256: sha256(bytes)});
      assert.equal(reply.status, 200);
      const originals = JSON.parse(bytes).blobs.map(blob => {
        assert.equal(typeof blob.deleted, 'boolean');
        return {envelope: {id: blob.id, user: blob.user, updated_at: blob.updated_at, deleted: blob.deleted},
          ciphertext: blob.ciphertext, nonce: blob.nonce, payload_json: openPayload(blob, account.urk)};
      });
      await save('authenticated-server-originals', originals);
      assert(originals.some(value => value.envelope.id === source.receipt.id));
      phase({cell, phase: receiverPolicy === 'default_off' ? 'receiver_first_sync' : 'receiver_prepare'});
      const receive = async ({target, env, enabled}) => {
        if (receiverPolicy === 'controlled_writers') {
          await save('receiver-enable', enabled);
          assert.equal(enabled.cli_sha256, receipt.binaries.pre_cutover_metadata_cli.sha256);
          assert.equal(enabled.runtime_sha256, receipt.binaries.old.sha256);
        }
        phase({cell, phase: 'receiver_first_sync'});
        const database = join(env.RSRS_DATA_DIR, 'rsrs.db');
        const before = goldenSnapshot(database, {transaction: true});
        await save('receiver-before', {manifest: databaseManifest(before), database: before});
        receipt.gate_before = gateValues(before);
        receipt.status_before = await target.request({method: 'GET', path: '/v1/sync/status'});
        await save('receiver-status-before', receipt.status_before);
        const sessionBytes = await readFile(join(env.RSRS_DATA_DIR, 'session.json'));
        const session = JSON.parse(sessionBytes);
        receipt.receiver_binding = {account: session.user, address: session.addr, session_sha256: sha256(sessionBytes)};
        await save('receiver-binding', receipt.receiver_binding);
        // Preserve every control response before syncTerminal can assert on it.
        const traced = {request: async request => {
          try {
            const reply = await target.request(request);
            await appendFile(join(directory, 'receiver-http.jsonl'), JSON.stringify({request, reply}) + '\n');
            return reply;
          } catch (error) {
            await appendFile(join(directory, 'receiver-http.jsonl'), JSON.stringify({request, error: error.message}) + '\n');
            throw error;
          }
        }};
        let attempt_error;
        try { receipt.receiver_operation = await syncTerminal(traced); }
        catch (error) { attempt_error = error; receipt.receiver_attempt_error = error.message; }
        try { receipt.status_after = await traced.request({method: 'GET', path: '/v1/sync/status'}); }
        catch (error) { attempt_error ??= error; receipt.status_after_error = error.message; }
        finally {
          // No autosync or second sync is issued. Observe the terminal boundary
          // while this owned process is still open, before cleanup/cold reclaim.
          const after = goldenSnapshot(database, {transaction: true});
          receipt.gate_after = gateValues(after);
          receipt.changed_tables = changedTables(before, after);
          receipt.added_memory_ids = after.tables.memories.rows.filter(row =>
            !before.tables.memories.rows.some(original => original.id === row.id)).map(row => row.id);
          await save('receiver-after', {manifest: databaseManifest(after), database: after});
          await save('receiver-result', receipt);
          // Evidence precedes all outcome and preservation assertions.
          (receiverPolicy === 'default_off' ? assertDefaultGate : assertControlledGate)(receipt.gate_before, receipt.gate_after);
          assert.deepEqual({account: session.user, address: session.addr}, {account: account.user, address: account.addr});
          assert.equal(receipt.status_before.status, 200);
          assert.equal(receipt.status_before.data.remote_configured, true);
          assert.equal(before.tables.memories.rows.length, 0, 'Receiver starts with no business rows');
          if (attempt_error) throw attempt_error;
          assert.equal(receipt.status_after.status, 200);
          for (const id of receipt.added_memory_ids) assertIncomingOriginal(readRewriteSnapshot(after, id, source.urk),
            originals.find(value => value.envelope.id === id));
          if (receipt.receiver_operation.state === 'completed') {
            assertIncomingOriginal(readRewriteSnapshot(after, source.receipt.id, source.urk),
              originals.find(value => value.envelope.id === source.receipt.id));
            if (receiverPolicy === 'controlled_writers') {
              for (const original of originals) assertIncomingOriginal(
                readRewriteSnapshot(after, original.envelope.id, source.urk), original);
            }
            receipt.decision = 'RECEIVED_EXACT; DIAGNOSTIC_ONLY';
          } else {
            assert.equal(receipt.receiver_operation.state, 'failed');
            assert.equal(receipt.status_after.data.state, 'error');
            assert.equal(typeof receipt.status_after.data.error, 'string');
            assert(receipt.status_after.data.error.length > 0, 'Failure needs detailed sync status');
            assertOriginalMemories(before.tables.memories, after.tables.memories);
            receipt.decision = 'FAILED_WITH_CAPTURED_DETAIL; NOT_ACCEPTANCE';
          }
        }
      };
      if (receiverPolicy === 'controlled_writers') {
        await metadataReceiver(old, preview, account, metadataCli, participants, directory, receive);
      } else await withRuntime(old, {syntheticReady: true}, receive, {syncAccount: account});
      phase({cell, phase: 'writer_cold'});
    }, directory, options);
  } catch (error) {
    receipt.decision = 'HARNESS_FAILED';
    receipt.error = error.message;
  }
  receipt.responses = responses().filter(event => event.context?.cell === cell);
  return receipt;
}
