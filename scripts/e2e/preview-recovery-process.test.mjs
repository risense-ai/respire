import assert from 'node:assert/strict';
import {test} from 'node:test';
import {assertPendingCaptures} from './preview-recovery-process.mjs';

function fixture() {
  const expected = {createdId: 'created', deletedId: 'legacy',
    createdPayload: {content: 'first capture', updated_at: '2026-12-28T00:00:01.000Z'},
    editedPayload: {content: 'edited capture', updated_at: '2026-12-28T00:00:04.000Z'},
    deletedPayload: {content: 'original reversible body', updated_at: '2026-01-01T00:00:00.000Z'},
    deletedClock: '2026-12-28T00:00:03.000Z',
    deleteStarted: Date.parse('2026-12-28T00:00:02.999Z'), deleteFinished: Date.parse('2026-12-28T00:00:03.001Z')};
  const original = [{seq: {integer: '1'}, op_id: 'original', id: 'legacy', parent_op_id: null,
    updated_at: '2026-01-01T00:00:00.000Z',
    ciphertext: 'retained-sealed-bytes', nonce: 'retained-nonce', embedding_enc: 'retained-embedding',
    local_payload: null, deleted: {integer: '0'}, state: 'pending'}];
  const capture = (seq, id, op, parent, payload, clock, deleted) => ({seq: {integer: String(seq)},
    id, op_id: op, parent_op_id: parent, user: 'fixture', state: 'unsealed', updated_at: clock,
    deleted: {integer: deleted}, local_payload: {blob: Buffer.from(JSON.stringify(payload)).toString('hex')}});
  const queue = structuredClone(original);
  queue.push(capture(2, 'created', 'create', null, expected.createdPayload, expected.createdPayload.updated_at, '0'),
    capture(3, 'created', 'edit', 'create', expected.editedPayload, expected.editedPayload.updated_at, '0'),
    capture(4, 'legacy', 'delete', 'original', expected.deletedPayload, expected.deletedClock, '1'));
  return {queue, original, expected};
}

test('exact pending identities, version payloads, clocks and ancestry pass', () => {
  const {queue, original, expected} = fixture();
  assertPendingCaptures(queue, original, expected);
});

test('service clock bounds tolerate a different client clock origin', () => {
  const {queue, original, expected} = fixture();
  expected.deleteStarted = Date.parse(expected.deletedClock) + 1;
  expected.deleteFinished = expected.deleteStarted + 1;
  assertPendingCaptures(queue, original, expected);
});

test('deletion version must advance even inside service clock bounds', () => {
  const {queue, original, expected} = fixture();
  original[0].updated_at = expected.deletedClock;
  queue[0].updated_at = expected.deletedClock;
  assert.throws(() => assertPendingCaptures(queue, original, expected), assert.AssertionError);
});

for (const clock of ['2026-01-01T00:00:00.000Z', '2026-12-28T00:00:00.999Z', '2026-12-28T00:00:04.001Z']) {
  test('deletion oracle rejects a version outside service bounds ' + clock, () => {
    const {queue, original, expected} = fixture();
    expected.deletedClock = clock;
    queue[3].updated_at = clock;
    assert.throws(() => assertPendingCaptures(queue, original, expected), assert.AssertionError);
  });
}

for (const [name, corrupt] of [
  ['wrong first body', queue => { queue[1].local_payload = queue[2].local_payload; }],
  ['wrong edit body', queue => { queue[2].local_payload = queue[1].local_payload; }],
  ['wrong reversible deletion body', queue => { queue[3].local_payload = queue[1].local_payload; }],
  ['wrong clock', queue => { queue[2].updated_at = '2026-01-01T00:00:00Z'; }],
  ['wrong deletion flag', queue => { queue[3].deleted.integer = '0'; }],
  ['changed original envelope', queue => { queue[0].ciphertext = 'replacement'; }],
  ['extra operation', queue => { queue.push({...queue[2], op_id: 'extra'}); }],
  ['missing operation', queue => { queue.pop(); }],
  ['lost ancestry', queue => { queue[2].parent_op_id = null; }],
]) {
  test('pending oracle rejects ' + name, () => {
    const {queue, original, expected} = fixture();
    corrupt(queue);
    assert.throws(() => assertPendingCaptures(queue, original, expected), assert.AssertionError);
  });
}
