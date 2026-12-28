import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test} from 'node:test';
import {loopbackPort} from '../../targets.mjs';
import {openPayload, richPayload, sha256} from './preview-privacy-source.mjs';
import {migratedDevice} from './preview-device.mjs';
import {assertRefusal, assertRewrite, localOldRewrite, readRewrite, seedRewriteSource} from './rich-rewrite-407.mjs';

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
