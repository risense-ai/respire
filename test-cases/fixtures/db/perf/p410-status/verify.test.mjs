import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const records = name => read(name).trim().split(/\r?\n/).map(JSON.parse);
const current = records(process.argv.includes('--control-as-candidate')
  ? 'control.jsonl' : 'current.jsonl');
const control = records('control.jsonl');
const frozen = records('../scope-control.jsonl');
assert.deepEqual(current.map(row => row.rows), [1000, 100000]);
assert.deepEqual(control.map(row => row.rows), [1000, 100000]);

for (const rows of [1000, 100000]) {
  test(`${rows} status receipts preserve the frozen fixture and live authority`, () => {
    const baseline = frozen.find(row => row.rows === rows);
    const candidate = current.find(row => row.rows === rows);
    const original = control.find(row => row.rows === rows);
    for (const record of [candidate, original]) {
      assert.equal(record.sha256, baseline.sha256);
      assert.deepEqual(record.cached_io, [0, 0, 0]);
      assert.deepEqual(record.authenticated_io, record.authority_io);
      assert.equal(record.revoked_token_status, 401);
      assert.equal(record.changed_profile_status, 503);
      assert.deepEqual(record.rejected_scopes, {
        account: 401, generation: 401, instance: 401, vault_epoch: 401,
      });
      assert.equal(record.republished_memory_count, rows);
      assert.deepEqual(record.problem, baseline.problem);
      assert.deepEqual(record.phases, baseline.phases);
      assert.equal(record.publication_io.length, 3);
      assert.ok(record.publication_io.every(n => Number.isSafeInteger(n) && n >= 0));
    }
    assert.deepEqual(candidate.authority_io, original.authority_io);
    assert.ok(candidate.publication_io[0] < original.publication_io[0],
      'publication must remove duplicate verification reads');
    console.log('Publication I/O reduction at', rows,
      original.publication_io.map((n, i) => n - candidate.publication_io[i]));
    // Report authority regression; never convert it into a new allowance.
    console.log('Authority I/O above #365 at', rows,
      candidate.authority_io.map((n, i) => n - baseline.authority_io[i]));
  });
}

test('recorded source identities match the restored draft', () => {
  const manifest = JSON.parse(read('sources.json'));
  for (const source of manifest.sources) {
    const actual = createHash('sha256').update(readFileSync(source.path)).digest('hex');
    assert.equal(actual, source.sha256, source.path);
  }
});
