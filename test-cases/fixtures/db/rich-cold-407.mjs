// Independent safety oracle for the pinned old client's completed-history reclaim.
import assert from 'node:assert/strict';

export function verifyLegacyCold(before, after, server) {
  assert.deepEqual(after.schema, before.schema);
  assert.deepEqual(Object.keys(after.tables), Object.keys(before.tables));
  const reclaimed = {};
  for (const [name, table] of Object.entries(before.tables)) {
    if (!['sync_inbox', 'sync_outbox'].includes(name)) {
      assert.deepEqual(after.tables[name], table, 'Every original typed cell remains exact in ' + name);
      continue;
    }
    const current = after.tables[name];
    assert.deepEqual(current.columns, table.columns);
    const identity = name === 'sync_outbox' ? row => JSON.stringify(row.seq)
      : row => JSON.stringify([row.epoch, row.rev]);
    const original = new Map(table.rows.map(row => [identity(row), row]));
    for (const row of current.rows) assert.deepEqual(row, original.get(identity(row)), 'No added or modified cold queue row');
    const retained = new Set(current.rows.map(identity));
    const removed = table.rows.filter(row => !retained.has(identity(row)));
    for (const row of removed) {
      if (name === 'sync_outbox') {
        assert(['applied', 'legacy'].includes(row.state), 'Pending, conflict and unconfirmed operations cannot be reclaimed');
        assert(!table.rows.some(child => child.state === 'pending' && child.parent_op_id === row.op_id), 'Pending lineage survives');
        assert(!before.tables.sync_resolution_outbox?.rows.some(value => value.restore_op_id === row.op_id), 'Recovery dependencies survive');
        const remote = server.find(value => value.id === row.id);
        assert(remote, 'Every removed completed upload has an independent server original');
        for (const key of ['id', 'user', 'ciphertext', 'nonce', 'updated_at']) assert.equal(remote[key], row[key]);
        assert.equal(remote.deleted, row.deleted.integer === '1');
        if (row.state === 'legacy') {
          const local = after.tables.memories.rows.find(value => value.id === row.id);
          assert(local, 'A reclaimed legacy upload retains its unchanged local original');
          for (const key of ['id', 'ciphertext', 'nonce', 'updated_at', 'deleted']) assert.deepEqual(local[key], row[key]);
        }
      } else {
        assert.equal(row.status, 'applied');
        assert.equal(row.decode_error, '');
        assert(!after.tables.sync_outbox.rows.some(value => row.op_id != null && value.op_id === row.op_id),
          'A retained upload still depends on its incoming receipt');
        assert(!before.tables.sync_resolution_outbox?.rows.some(value =>
          value.epoch === row.epoch && JSON.stringify(value.conflict_rev) === JSON.stringify(row.rev)), 'Pending decisions survive');
        assert(after.tables.sync_remote_heads.rows.some(head => head.id === row.id && head.wire === row.wire),
          'The complete original ciphertext/envelope remains in an unchanged local head');
      }
    }
    reclaimed[name] = removed.length;
  }
  return {classification: 'VERIFIED_COMPLETED_RECLAMATION; ALL_BUSINESS_AND_PENDING_STATE_EXACT', reclaimed};
}
