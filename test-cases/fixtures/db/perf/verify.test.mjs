import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = name => readFileSync(new URL(name, import.meta.url), 'utf8').trim();
const caps = JSON.parse(read('budgets.json'));
const controls = read('scope-control.jsonl').split(/\r?\n/).map(line => JSON.parse(line));
const raw = read('windows.jsonl').split(/\r?\n/).map(line => JSON.parse(line));
const queue = Object.fromEntries(raw.filter(r => r.cohort).map(r => [r.cohort, r]));
const MiB = 1024 ** 2;
const roundUp = (value, unit) => Math.ceil(value / unit) * unit;

for (const rows of [1000, 100000]) {
  test(rows + ' exact-ID writes and status evidence', () => {
    const write = raw.find(r => r.rows === rows && r.runs);
    const status = raw.find(r => r.rows === rows && r.cached_io);
    assert.equal(write.runs.length, 5);
    for (const run of write.runs) {
      assert.equal(run.ns.length, 100);
      assert.ok(run.ns.every(n => Number.isSafeInteger(n) && n > 0));
      const sorted = [...run.ns].sort((a, b) => a - b);
      assert.equal(sorted[49], run.p50_ns);
      assert.equal(sorted[94], run.p95_ns);
    }
    for (const key of ['p50_ns', 'p95_ns']) {
      assert.equal(caps.windowsX64[rows][key], Math.max(...write.runs.map(run => run[key])));
    }
    assert.deepEqual(write.queries.map(q => q.statement), ['SELECT', 'UPDATE']);
    for (const query of write.queries) {
      assert.equal(query.visits, caps.maxVisits[query.statement]);
      assert.equal(query.fullscan_steps, 0);
      assert.match(query.plan[0], /^SEARCH memories USING INDEX .*\(id=\?\)$/);
    }
    assert.deepEqual(status.cached_io, [0, 0, 0]);
    const control = controls.find(r => r.rows === rows);
    assert.equal(control.sha256, status.sha256);
    assert.deepEqual(control.cached_io, status.cached_io);
    assert.deepEqual(control.authenticated_io, status.authenticated_io);
    assert.deepEqual(control.authenticated_io, control.authority_io, 'extra warm snapshot I/O');
    assert.equal(status.phases.store_not_ready, rows === 1000 ? 1 : 2);
    assert.deepEqual(status.problem, {
      code: 'runtime_unavailable', detail: 'Runtime unavailable', phase: 'store_not_ready',
      retryable: true, status: 503, title: 'Runtime unavailable', type: 'about:blank',
    });
    // Preserve failures in the historical receipt. Never promote them to allowances.
    assert.equal(caps.warmProbes, 0);
    assert.equal(status.authenticated_io.length, 3);
    if (process.argv.includes('--gate')) {
      assert.deepEqual(status.authenticated_io, [0, 0, 0], 'authenticated warm poll performed I/O');
    } else if (status.authenticated_io.some(n => n > caps.warmProbes)) {
      console.log('Historical authenticated I/O at', rows, status.authenticated_io);
    }
  });
}

test('offline retention and separate framed cleanup', () => {
  assert.equal(raw.length, 8);
  assert.equal(caps.unboundCloudOperations, 0);
  assert.equal(caps.eligiblePostCleanupBytes, 0);
  assert.equal(caps.batchBytes, MiB);
  assert.equal(caps.fullscanSteps, 0);
  assert.deepEqual(caps.maxVisits, { SELECT: 1, UPDATE: 1 });
  for (const receipt of raw) assert.match(receipt.sha256, /^[0-9a-f]{64}$/);
  for (const cohort of [queue.unbound, queue.oversized]) {
    assert.equal(cohort.body_bytes, MiB);
    assert.equal(cohort.peak.history, 100);
    assert.deepEqual(cohort.peak, cohort.after);
    assert.deepEqual(cohort.batch_bytes, []);
  }
  assert.equal(queue.unbound.sha256, queue.oversized.sha256);
  assert.notEqual(queue.large.sha256, queue.oversized.sha256);
  assert.equal(queue.large.body_bytes, MiB);
  assert.equal(queue.large.peak.history, 0);
  const send = queue.sendable;
  assert.equal(send.body_bytes, 65536);
  assert.equal(send.peak.history, 100);
  assert.ok(send.batch_bytes.length > 0);
  assert.ok(send.batch_bytes.every(bytes => bytes > 0 && bytes <= caps.batchBytes));
  assert.equal(send.after.history, 0);
  assert.equal(send.after.live_bytes, caps.eligiblePostCleanupBytes);
});

test('resource ceilings follow the frozen capacity model', () => {
  const largest = Math.max(...raw.filter(r => r.source || r.before).map(r => (r.source ?? r.before).db_bytes));
  const source = roundUp(largest, 64 * MiB);
  const limit = (fixture, slack, unit) => roundUp(
    fixture.peak.live_bytes + 100 * fixture.body_bytes + slack * MiB, unit * MiB);
  assert.deepEqual(caps.platforms.map(p => p.os), ['windows', 'linux', 'macos']);
  for (const platform of caps.platforms) {
    assert.equal(platform.oversizedBytes, limit(queue.oversized, 16, 16));
    assert.equal(platform.sendableBytes, limit(queue.sendable, 2, 8));
    assert.equal(platform.migrationSeconds, roundUp(100000 / 500 + source / (4 * MiB), 60));
    assert.equal(platform.peakRssBytes, 256 * MiB + source);
    assert.equal(platform.additionalDiskBytes, 6 * source);
  }
});
