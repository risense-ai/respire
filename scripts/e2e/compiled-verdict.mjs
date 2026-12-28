// Keep a missing required scenario visible even if a future runner exits zero.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const output = readFileSync(process.argv[2], 'utf8').split(/\r?\n/);
const gates = [
  ['E2E-002', 'downloadModel', 'slow owned download with observable progress'],
  ['E2E-003', 'switchModel', 'installed CPU candidate and responsive incumbent'],
  ['E2E-004', 'rollbackModel', 'accepted candidate that fails verification with a working incumbent'],
  ['E2E-008', 'installed active and candidate models', 'probe and protect active/in-flight weights from deletion'],
];
const missing = [];
for (const [id, input, requirement] of gates) {
  const records = output.filter(line => new RegExp('^(PASS|FAIL|SKIP) COMPILED RUNTIME ' + id + ' ').test(line));
  if (records.length !== 1 || !records[0].startsWith('PASS ')) missing.push(id + ' requires ' + input + ': ' + requirement);
}
assert.equal(missing.length, 0, missing.join('\n'));
assert.equal(output.filter(line => line === 'SUMMARY passed=8 skipped=0 failures=0 preflight=false').length, 1,
  'All eight compiled scenarios must pass in one verification run');
for (const gate of [
  'PASS COMPILED HEADLESS CREDENTIALS',
  'PASS COMPILED CLI-FREE PLUGINS',
  'PASS COMPILED CLI CORE WORKFLOW',
  'PASS COMPILED CLI INJECT',
  'PASS COMPILED GOLDEN DB UPGRADE',
  'PASS COMPILED PREVIEW PROCESS RECOVERY',
]) {
  assert.equal(output.filter(line => line === gate).length, 1, `Missing compiled E2E gate: ${gate}`);
}
