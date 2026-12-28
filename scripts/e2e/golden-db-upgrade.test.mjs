import assert from 'node:assert/strict';
import {copyFile, mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {test} from 'node:test';
import {goldenSnapshot, seedGolden, verifyGoldenDbRefusal, verifyGoldenDbUpgrade} from './golden-db-upgrade.mjs';

test('Golden source retains marker 0, populated authority and trigger-created history', async () => {
  const root = await mkdtemp(join(tmpdir(), 'respire-golden-oracle-'));
  try {
    const path = join(root, 'source.db');
    const row = await seedGolden(path);
    const source = goldenSnapshot(path);
    assert.equal(source.version, 0);
    for (const name of ['memories', 'sync_outbox', 'review_history', 'access_grants', 'query_log', 'skill_runs', 'entry_audit']) {
      assert.equal(source.tables[name].rows.length, 1, `Nonempty ${name} witness`);
    }
    assert.equal(source.tables.memories.rows[0].ciphertext, row.ciphertext);
    assert.equal(source.tables.sync_outbox.rows[0].ciphertext, row.ciphertext);
    assert.equal(source.tables.sync_outbox.rows[0].state, 'pending');
    assert.equal(source.schema.filter(item => item.type === 'trigger').length, 29);
    const backup = join(root, 'backup.db');
    await copyFile(path, backup);
    assert.deepEqual(goldenSnapshot(backup), source, 'Clean control must match all typed cells and schema');
    assert.deepEqual(goldenSnapshot(path), source, 'Stock read oracle must leave source unchanged');
  } finally {
    await rm(root, {recursive: true, force: true, maxRetries: 3});
  }
});

for (const [name, sql] of [
  ['grant bytes', "UPDATE access_grants SET token_hash='corrupted'"],
  ['ordered query values', `UPDATE query_log SET candidates='["other","fixture"]'`],
  ['pending operation loss', 'DELETE FROM sync_outbox'],
  ['unknown schema', 'CREATE TABLE extra_authority(value TEXT)'],
]) {
  test(`Full backup oracle detects ${name}`, async () => {
    const root = await mkdtemp(join(tmpdir(), 'respire-golden-oracle-'));
    try {
      const path = join(root, 'source.db');
      const copy = join(root, 'mutated.db');
      await seedGolden(path);
      const source = goldenSnapshot(path);
      await copyFile(path, copy);
      const db = new DatabaseSync(copy);
      try { db.exec(sql); } finally { db.close(); }
      assert.throws(() => assert.deepEqual(goldenSnapshot(copy), source), assert.AssertionError,
        'A mutated value must fail the same full comparison used for the native backup');
      assert.deepEqual(goldenSnapshot(path), source, 'Mutation controls must leave original intact');
    } finally {
      await rm(root, {recursive: true, force: true, maxRetries: 3});
    }
  });
}

const binary = process.env.RESPIRE_GOLDEN_RUNTIME;
test('native Golden explicit migration, custody, preservation and keyless restart',
  {skip: !binary && 'Set RESPIRE_GOLDEN_RUNTIME to an isolated native candidate binary', timeout: 120_000},
  async () => verifyGoldenDbUpgrade(binary));
test('native Golden onememory.db positive migration, full backup parity and keyless cold restart',
  {skip: !binary && 'Set RESPIRE_GOLDEN_RUNTIME to an isolated native candidate binary', timeout: 120_000},
  async () => verifyGoldenDbUpgrade(binary, 'onememory.db'));
for (const schema of ['unknown', 'newer']) {
  test(`native Golden ${schema} schema refuses startup without source mutation`,
    {skip: !binary && 'Set RESPIRE_GOLDEN_RUNTIME to an isolated native candidate binary', timeout: 60_000},
    async () => verifyGoldenDbRefusal(binary, schema));
}
