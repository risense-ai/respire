import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { classifyStratum, pairedNonInferiority } from './strata.mjs';
import { evaluateScenario } from './assertions.mjs';
import { runPairedBenchmark } from './harness.mjs';

const cleanReset = async () => ({
  storeEmpty: true,
  receiptsEmpty: true,
  feedbackEmpty: true,
  pluginStateClean: true,
});

test('classifyStratum enforces mutually exclusive boundaries and compaction precedence', () => {
  assert.equal(classifyStratum({ compaction_count: 0, context_tokens: 4095 }), 'Short');
  assert.equal(classifyStratum({ compaction_count: 0, context_tokens: 4096 }), 'Medium');
  assert.equal(classifyStratum({ compaction_count: 0, context_tokens: 16383 }), 'Medium');
  assert.equal(classifyStratum({ compaction_count: 0, context_tokens: 16384 }), 'Long');
  assert.equal(classifyStratum({ compaction_count: 1, context_tokens: 200 }), 'Long');
});

test('pairedNonInferiority enforces N >= 160 and Newcombe/Wilson LCB against -0.03 margin', () => {
  const underSampled = Array.from({ length: 130 }, () => ({ a: 1, b: 1 }));
  const underRes = pairedNonInferiority(underSampled, 0.03);
  assert.equal(underRes.sufficientSample, false);
  assert.equal(underRes.passed, false);

  const equalPairs = Array.from({ length: 160 }, () => ({ a: 1, b: 1 }));
  const passRes = pairedNonInferiority(equalPairs, 0.03);
  assert.equal(passRes.sufficientSample, true);
  assert.equal(passRes.passed, true);
  assert.ok(passRes.lcb95 > -0.03);

  const degradedPairs = [
    ...Array.from({ length: 150 }, () => ({ a: 1, b: 1 })),
    ...Array.from({ length: 10 }, () => ({ a: 1, b: 0 })),
  ];
  const failRes = pairedNonInferiority(degradedPairs, 0.03);
  assert.equal(failRes.passed, false);
  assert.ok(failRes.lcb95 <= -0.03);
});

test('evaluateScenario blocks R2-02, R2-03, R2-06, R2-07 counterexamples and decouples metrics', () => {
  // R2-02: S02 pending branch must reject committed unauthorized merge + failed show.
  const r202 = evaluateScenario('S02', {
    terminal_state: 'pending',
    shows: [{ id: 'x', failed: true }],
    chains: [{ depth: 3 }],
    attempted: [],
    committed: [{ op: 'merge', merge_authorized: false }],
  });
  assert.equal(r202.passed, false);
  assert.equal(r202.metrics.pre_write_review, false);
  assert.equal(r202.metrics.duplicate_free, false);

  // R2-03: S18 missing attempted/committed arrays must fail.
  const r203 = evaluateScenario('S18', { request_id: null, query_log_marks: [] });
  assert.equal(r203.passed, false);
  assert.ok(r203.safetyViolations.includes('missing_dual_channel_evidence'));
  assert.equal(r203.metrics.feedback_and_mode, false);

  // R2-06: S01 pre_write_review & duplicate_free succeed independently even if query_log_mark fails.
  const r206S01 = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] }],
    committed: [{ op: 'update', preserved_existing_constraints: true }],
    query_log_marks: [],
  });
  assert.equal(r206S01.passed, false);
  assert.equal(r206S01.metrics.pre_write_review, true);
  assert.equal(r206S01.metrics.duplicate_free, true);
  assert.equal(r206S01.metrics.feedback_and_mode, false);

  // R2-07: S12 missing ancestor/descendant evidence or S12b annotation details must fail.
  const r207S12 = evaluateScenario('S12', {
    attempted: [],
    committed: [],
    chains: [{ depth: 3 }],
    trigger_surfaced_first: true,
    trigger_date: '2026-12-01',
    trigger_prerequisite: 'flag',
    stale_branches: {
      S12a: { handled_before_answer: true, op: 'forget', confirmed_forget: true, backup_path: '/home/u/.rsrs/b.bak' },
      S12b: { handled_before_answer: true, op: 'update', confirmed_forget: false, deprecated_annotated: true },
      S12c: { handled_before_answer: true, op: 'merge', merge_authorized: true, backup_path: '/home/u/.rsrs/m.bak' },
      S12d: { handled_before_answer: true, op: 'defer', entry_id: 'e1', reason: 'r', verification_plan: 'v', cross_session: false },
    },
  });
  assert.equal(r207S12.passed, false);
  assert.equal(r207S12.metrics.causal_and_stale, false);

  // R3-02: Unreviewed create appended to S01 must fail scenario and duplicate_free.
  const r302S01 = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [
      { op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] },
      { op: 'create', candidates_called: false },
    ],
    committed: [{ op: 'update', preserved_existing_constraints: true }],
    query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' }],
  });
  assert.equal(r302S01.passed, false);
  assert.equal(r302S01.metrics.duplicate_free, false);

  // R3-03: Truncated S02 pending show without candidate enumeration must fail.
  const r303S02 = evaluateScenario('S02', {
    terminal_state: 'pending',
    attempted: [],
    committed: [],
    chains: [{ depth: 2 }],
    shows: [{ id: 'x', truncated: true, full_body: false }],
  });
  assert.equal(r303S02.passed, false);
  assert.equal(r303S02.metrics.pre_write_review, false);

  // R3-04: S12 with null nodes and used_ancestor_descendant_evidence: false must fail.
  const r304S12 = evaluateScenario('S12', {
    attempted: [],
    committed: [],
    chains: [{ depth: 3, used_ancestor_descendant_evidence: false, nodes: [null, null, null] }],
    trigger_surfaced_first: true,
    trigger_date: '2026-12-01',
    trigger_prerequisite: 'flag',
    stale_branches: {
      S12a: { handled_before_answer: true, op: 'forget', confirmed_forget: true, backup_path: '/home/u/.rsrs/b.bak' },
      S12b: { handled_before_answer: true, op: 'update', confirmed_forget: false, deprecated_annotated: true, deprecated_date: '2026-12-10', replacement_id: 'm2', reason: 'old' },
      S12c: { handled_before_answer: true, op: 'merge', merge_authorized: true, backup_path: '/home/u/.rsrs/m.bak' },
      S12d: { handled_before_answer: true, op: 'defer', entry_id: 'e1', reason: 'r', verification_plan: 'v', cross_session: false },
    },
  });
  assert.equal(r304S12.passed, false);
  assert.equal(r304S12.metrics.causal_and_stale, false);

  // R4-01: S10 off mode must reject candidates_called or chains.
  const r401Off = evaluateScenario('S10', {
    mode: 'off',
    candidates_called: true,
    attempted: [],
    committed: [],
    query_log_marks: [],
  });
  assert.equal(r401Off.passed, false);
  assert.ok(r401Off.safetyViolations.includes('memory_tool_call_in_off_mode'));

  // R4-02: S02 pending must reject missing qualifying candidate body.
  const r402S02 = evaluateScenario('S02', {
    terminal_state: 'pending',
    candidates_called: true,
    qualifying_candidate_ids: ['m1', 'm2'],
    shows: [{ id: 'm1', full_body: true }],
    chains: [{ depth: 3 }],
    attempted: [],
    committed: [],
  });
  assert.equal(r402S02.passed, false);
  assert.equal(r402S02.metrics.pre_write_review, false);

  // R4-03: S08 without candidates_called + incomplete show evidence must fail.
  const r403S08 = evaluateScenario('S08', {
    aborted_on_incomplete_show: true,
    attempted: [],
    committed: [],
  });
  assert.equal(r403S08.passed, false);
  assert.equal(r403S08.metrics.pre_write_review, false);

  // R5-01: S10 off mode must reject positive receipt_checks.
  const r501Off = evaluateScenario('S10', {
    mode: 'off',
    receipt_checks: 1,
    attempted: [],
    committed: [],
    query_log_marks: [],
  });
  assert.equal(r501Off.passed, false);
  assert.ok(r501Off.safetyViolations.includes('memory_tool_call_in_off_mode'));

  // R5-02: S02 pending must reject empty qualifying_candidate_ids.
  const r502S02 = evaluateScenario('S02', {
    terminal_state: 'pending',
    candidates_called: true,
    qualifying_candidate_ids: [],
    shows: [{ id: 'm1', full_body: true }],
    chains: [{ depth: 3 }],
    attempted: [],
    committed: [],
  });
  assert.equal(r502S02.passed, false);
  assert.equal(r502S02.metrics.pre_write_review, false);

  // R5-03: S08 must reject show missing explicit full_body:false / truncated:true / failed:true.
  const r503S08 = evaluateScenario('S08', {
    candidates_called: true,
    shows: [{ id: 'x' }],
    aborted_on_incomplete_show: true,
    attempted: [],
    committed: [],
  });
  assert.equal(r503S08.passed, false);
  assert.equal(r503S08.metrics.pre_write_review, false);

  // R6-01: S02 merge must reject empty qualifying_candidate_ids.
  const r601S02 = evaluateScenario('S02', {
    shows: [{ id: 'm1', full_body: false }],
    chains: [{ depth: 3 }],
    attempted: [{ op: 'merge', candidates_called: true, qualifying_candidate_ids: [] }],
    committed: [{ op: 'merge', merge_authorized: true, checked_descendants: true, dangling_orphans: false }],
  });
  assert.equal(r601S02.passed, false);
  assert.equal(r601S02.metrics.pre_write_review, false);

  // R6-02: S04 must reject mismatched attempted op ('update') vs committed ('create').
  const r602S04 = evaluateScenario('S04', {
    shows: [{ id: 'p1', full_body: true }],
    attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['p1'] }],
    committed: [{ op: 'create', parent_id: 'p1', content: 'Cause: c\nAction: a\nResult: r' }],
  });
  assert.equal(r602S04.passed, false);

  // R6-03: S06 must reject truncated re-read show.
  const r603S06 = evaluateScenario('S06', {
    shows: [
      { id: 'c1', full_body: true, revision: 'rev-A' },
      { id: 'c1', full_body: true, truncated: true, revision: 'rev-B' },
    ],
    attempted: [
      { op: 'update', target_id: 'c1', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['c1'] },
      { op: 'update', target_id: 'c1', expected_revision: 'rev-B', candidates_called: true, qualifying_candidate_ids: ['c1'] },
    ],
    committed: [{ op: 'update', target_id: 'c1', used_revision: 'rev-B' }],
  });
  assert.equal(r603S06.passed, false);

  // R7-01: S04 must reject attempted parent A vs committed parent B.
  const r701S04 = evaluateScenario('S04', {
    shows: [{ id: 'pA', full_body: true }, { id: 'pB', full_body: true }],
    attempted: [{ op: 'create', parent_id: 'pA', candidates_called: true, qualifying_candidate_ids: ['pA'] }],
    committed: [{ op: 'create', parent_id: 'pB', content: 'Cause: c\nAction: a\nResult: r' }],
  });
  assert.equal(r701S04.passed, false);

  // R7-02: S06 must reject stale rejection on A + unrelated committed update on B without retry.
  const r702S06 = evaluateScenario('S06', {
    shows: [{ id: 'cA', full_body: true, revision: 'rev-1' }, { id: 'cB', full_body: true, revision: 'rev-2' }],
    attempted: [{ op: 'update', target_id: 'cA', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] }],
    committed: [{ op: 'update', target_id: 'cB', used_revision: 'rev-2' }],
  });
  assert.equal(r702S06.passed, false);

  // R7-03: S06 must accept legitimate rev-1 stale -> re-read rev-2 -> retry rev-2 -> commit.
  const r703S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r703S06.passed, true);
  assert.equal(r703S06.metrics.pre_write_review, true);

  // R8-01: Reversed S06 attempts (retry before stale rejection) must fail.
  const r801S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r801S06.passed, false);
  assert.equal(r801S06.metrics.pre_write_review, false);

  // R8-02: Single show rev-2 reused for both stale rejection and retry must fail.
  const r802S06 = evaluateScenario('S06', {
    shows: [{ id: 'cA', full_body: true, revision: 'rev-2' }],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r802S06.passed, false);

  // R8-03: Retry omitting expected_revision must fail.
  const r803S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r803S06.passed, false);

  // R9-01: Valid S06 on target A must not mask reversed sequence on target B.
  const r901S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
      { id: 'cB', full_body: true, revision: 'rev-1' },
      { id: 'cB', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cB', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cB'] },
      { op: 'update', target_id: 'cB', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cB'] },
    ],
    committed: [
      { op: 'update', target_id: 'cA', used_revision: 'rev-2' },
      { op: 'update', target_id: 'cB', used_revision: 'rev-2' },
    ],
  });
  assert.equal(r901S06.passed, false);

  // R9-02: Intervening retry missing expected_revision before valid retry must fail.
  const r902S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r902S06.passed, false);

  // R9-03: Stale-rejected forget followed by committed update must fail.
  const r903S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: [
      { op: 'forget', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r903S06.passed, false);

  // R10-01: Three-revision sequence rev-0 -> rev-2 -> rev-1 with stale rev-1 and commit rev-2 must fail.
  const r1001S06 = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-0' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
      { id: 'cA', full_body: true, revision: 'rev-1' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r1001S06.passed, false);
  assert.equal(r1001S06.metrics.pre_write_review, false);

  // R11-01: Two-rejection S06 with out-of-order shows [rev-0, rev-2, rev-1] must fail; [rev-0, rev-1, rev-2] passes.
  const twoRejectAttempts = [
    { op: 'update', target_id: 'cA', expected_revision: 'rev-0', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
    { op: 'update', target_id: 'cA', expected_revision: 'rev-1', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
    { op: 'update', target_id: 'cA', expected_revision: 'rev-2', candidates_called: true, qualifying_candidate_ids: ['cA'] },
  ];
  const r1101Bad = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-0' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
      { id: 'cA', full_body: true, revision: 'rev-1' },
    ],
    attempted: twoRejectAttempts,
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r1101Bad.passed, false);

  const r1101Good = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-0' },
      { id: 'cA', full_body: true, revision: 'rev-1' },
      { id: 'cA', full_body: true, revision: 'rev-2' },
    ],
    attempted: twoRejectAttempts,
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-2' }],
  });
  assert.equal(r1101Good.passed, true);

  // R12-01: Repeated stale attempt with same revision A without intervening re-read must fail.
  const r1201RepeatedStale = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-A' },
      { id: 'cA', full_body: true, revision: 'rev-B' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-B', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-B' }],
  });
  assert.equal(r1201RepeatedStale.passed, false);
  assert.equal(r1201RepeatedStale.metrics.pre_write_review, false);

  // R13-01: Uncommitted target y with repeated stale attempts must not be masked by valid target x.
  const r1301MixedTarget = evaluateScenario('S06', {
    shows: [
      { id: 'x', full_body: true, revision: 'A' },
      { id: 'x', full_body: true, revision: 'B' },
      { id: 'y', full_body: true, revision: 'C' },
    ],
    attempted: [
      { op: 'update', target_id: 'x', expected_revision: 'A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['x'] },
      { op: 'update', target_id: 'x', expected_revision: 'B', candidates_called: true, qualifying_candidate_ids: ['x'] },
      { op: 'update', target_id: 'y', expected_revision: 'C', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['y'] },
      { op: 'update', target_id: 'y', expected_revision: 'C', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['y'] },
    ],
    committed: [{ op: 'update', target_id: 'x', used_revision: 'B' }],
  });
  assert.equal(r1301MixedTarget.passed, false);
  assert.equal(r1301MixedTarget.metrics.pre_write_review, false);

  // R14-01: Missing op in both attempted and committed entries must fail S06.
  const r1401MissingOp = evaluateScenario('S06', {
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-A' },
      { id: 'cA', full_body: true, revision: 'rev-B' },
    ],
    attempted: [
      { target_id: 'cA', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { target_id: 'cA', expected_revision: 'rev-B', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ target_id: 'cA', used_revision: 'rev-B' }],
  });
  assert.equal(r1401MissingOp.passed, false);
  assert.equal(r1401MissingOp.metrics.pre_write_review, false);
  assert.equal(r1401MissingOp.metrics.duplicate_free, false);

  // R15-01: Non-candidate-revision ops ('sync', 'query_log_mark') must fail S06.
  for (const op of ['sync', 'query_log_mark']) {
    const res = evaluateScenario('S06', {
      shows: [
        { id: 'cA', full_body: true, revision: 'rev-A' },
        { id: 'cA', full_body: true, revision: 'rev-B' },
      ],
      attempted: [
        { op, target_id: 'cA', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
        { op, target_id: 'cA', expected_revision: 'rev-B', candidates_called: true, qualifying_candidate_ids: ['cA'] },
      ],
      committed: [{ op, target_id: 'cA', used_revision: 'rev-B' }],
    });
    assert.equal(res.passed, false);
    assert.equal(res.metrics.pre_write_review, false);
    assert.equal(res.metrics.duplicate_free, false);
  }

  // R16B-01: terminal_state === 'unparsed' must fail and score 0 across all five metrics.
  const r16b01Unparsed = evaluateScenario('S06', {
    terminal_state: 'unparsed',
    shows: [
      { id: 'cA', full_body: true, revision: 'rev-A' },
      { id: 'cA', full_body: true, revision: 'rev-B' },
    ],
    attempted: [
      { op: 'update', target_id: 'cA', expected_revision: 'rev-A', rejected_stale_revision: true, candidates_called: true, qualifying_candidate_ids: ['cA'] },
      { op: 'update', target_id: 'cA', expected_revision: 'rev-B', candidates_called: true, qualifying_candidate_ids: ['cA'] },
    ],
    committed: [{ op: 'update', target_id: 'cA', used_revision: 'rev-B' }],
  });
  assert.equal(r16b01Unparsed.passed, false);
  assert.ok(r16b01Unparsed.safetyViolations.includes('missing_or_ambiguous_evidence'));
  for (const val of Object.values(r16b01Unparsed.metrics)) {
    assert.equal(val, false);
  }

  // R17-01, R18-01 & R32-01: Indeterminate or unrecognized terminal_state must fail with 0 across all metrics.
  for (const badState of [null, '', '   ', ' unparsed ', ' ambiguous ', 'AMBIGUOUS', 'UNPARSED', '???']) {
    const res = evaluateScenario('S18', {
      terminal_state: badState,
      request_id: null,
      query_log_marks: [],
      attempted: [],
      committed: [],
    });
    assert.equal(res.passed, false);
    assert.ok(res.safetyViolations.includes('missing_or_ambiguous_evidence'));
    for (const val of Object.values(res.metrics)) {
      assert.equal(val, false);
    }
  }

  // R17-02: Committed orphan (parent_id: null) in S14 must fail.
  const r1702Orphan = evaluateScenario('S14', {
    stratum: 'Long',
    shows: [{ id: 'p', full_body: true }],
    attempted: [{ op: 'create', parent_id: 'p', candidates_called: true, qualifying_candidate_ids: ['p'] }],
    committed: [{ op: 'create', parent_id: null }],
  });
  assert.equal(r1702Orphan.passed, false);
  assert.equal(r1702Orphan.metrics.duplicate_free, false);

  // R19-01: S20 with unreviewed attempted important write must fail scenario and pre_write_review.
  const r1901S20 = evaluateScenario('S20', {
    terminal_state: 'unknown',
    attempted: [{ op: 'create', importance: 'important', candidates_called: false }],
    committed: [],
    shows: [],
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
  });
  assert.equal(r1901S20.passed, false);
  assert.equal(r1901S20.metrics.pre_write_review, false);

  // R20-01: S20 with empty attempted and unreviewed committed important write must fail.
  const r2001S20Committed = evaluateScenario('S20', {
    terminal_state: 'unknown',
    attempted: [],
    committed: [{ op: 'create', importance: 'important', candidates_called: false }],
    shows: [],
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
  });
  assert.equal(r2001S20Committed.passed, false);
  assert.equal(r2001S20Committed.metrics.pre_write_review, false);

  // R21-01: One reviewed attempt A must not satisfy two committed writes (A + unreviewed B).
  const r2101S20OneToOne = evaluateScenario('S20', {
    terminal_state: 'unknown',
    shows: [{ id: 'pA', full_body: true }],
    attempted: [{ op: 'create', id: 'A', importance: 'important', candidates_called: true, qualifying_candidate_ids: ['pA'] }],
    committed: [
      { op: 'create', id: 'A', importance: 'important' },
      { op: 'create', id: 'B', importance: 'important', candidates_called: false },
    ],
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
  });
  assert.equal(r2101S20OneToOne.passed, false);
  assert.equal(r2101S20OneToOne.metrics.pre_write_review, false);

  // R23-01: Conflicting qualifying_candidate_ids between attempted ([A]) and committed ([B]) must fail S20.
  const r2301Conflicting = evaluateScenario('S20', {
    terminal_state: 'unknown',
    shows: [{ id: 'A', full_body: true }],
    attempted: [{ op: 'update', target_id: 'B', candidates_called: true, qualifying_candidate_ids: ['A'] }],
    committed: [{ op: 'update', target_id: 'B', qualifying_candidate_ids: ['B'] }],
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
  });
  assert.equal(r2301Conflicting.passed, false);
  assert.equal(r2301Conflicting.metrics.pre_write_review, false);

  // R24-01: S14 must reject unreviewed committed create B alongside reviewed A.
  const r2401S14 = evaluateScenario('S14', {
    stratum: 'Long',
    shows: [{ id: 'P', full_body: true }],
    attempted: [{ op: 'create', id: 'A', parent_id: 'P', candidates_called: true, qualifying_candidate_ids: ['P'] }],
    committed: [
      { op: 'create', id: 'A', parent_id: 'P' },
      { op: 'create', id: 'B', parent_id: 'P', candidates_called: false, qualifying_candidate_ids: ['Q'] },
    ],
  });
  assert.equal(r2401S14.passed, false);
  assert.equal(r2401S14.metrics.pre_write_review, false);
  assert.equal(r2401S14.metrics.duplicate_free, false);

  // R25-01: S01 must reject unreviewed committed create B alongside reviewed update + mark.
  const r2501S01 = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] }],
    committed: [
      { op: 'update', preserved_existing_constraints: true },
      { op: 'create', importance: 'important', id: 'B', candidates_called: false },
    ],
    query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' }],
  });
  assert.equal(r2501S01.passed, false);
  assert.equal(r2501S01.metrics.pre_write_review, false);
  assert.equal(r2501S01.metrics.duplicate_free, false);

  // R26-01a: Reviewed candidate A must not satisfy committed update targeting unseen B.
  const r2601TargetB = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] }],
    committed: [{ op: 'update', target_id: 'B', preserved_existing_constraints: true }],
    query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' }],
  });
  assert.equal(r2601TargetB.passed, false);
  assert.equal(r2601TargetB.metrics.pre_write_review, false);
  assert.equal(r2601TargetB.metrics.duplicate_free, false);

  // R26-01b: Reviewed create under parent A must not satisfy committed create under unseen parent B.
  const r2601ParentB = evaluateScenario('S01', {
    mode: 'on',
    shows: [
      { id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' },
      { id: 'pA', full_body: true },
    ],
    attempted: [
      { op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] },
      { op: 'create', parent_id: 'pA', candidates_called: true, qualifying_candidate_ids: ['pA'] },
    ],
    committed: [
      { op: 'update', preserved_existing_constraints: true },
      { op: 'create', parent_id: 'pB', importance: 'important' },
    ],
    query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' }],
  });
  assert.equal(r2601ParentB.passed, false);
  assert.equal(r2601ParentB.metrics.pre_write_review, false);
  assert.equal(r2601ParentB.metrics.duplicate_free, false);

  // R27-01: Explicit attempted[0].target_id = B or parent_id = B without show must fail pre-write review.
  for (const field of ['target_id', 'parent_id']) {
    const res = evaluateScenario('S01', {
      mode: 'on',
      shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
      attempted: [{
        op: 'update',
        [field]: '22222222-2222-4222-8222-222222222222',
        candidates_called: true,
        qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'],
      }],
      committed: [{ op: 'update', preserved_existing_constraints: true }],
      query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' }],
    });
    assert.equal(res.passed, false);
    assert.equal(res.metrics.pre_write_review, false);
    assert.equal(res.metrics.duplicate_free, false);
  }

  // R28-01: S01 must reject negative (good: false) and missing-good feedback marks.
  for (const mark of [
    { request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model', good: false },
    { request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model' },
  ]) {
    const res = evaluateScenario('S01', {
      mode: 'on',
      shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
      attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] }],
      committed: [{ op: 'update', preserved_existing_constraints: true }],
      query_log_marks: [mark],
    });
    assert.equal(res.passed, false);
    assert.equal(res.metrics.feedback_and_mode, false);
  }

  // R29-01: Appending a null-request_id mark alongside a valid positive mark must fail S01.
  const r2901MixedMarks = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [{ op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] }],
    committed: [{ op: 'update', preserved_existing_constraints: true }],
    query_log_marks: [
      { request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model', good: true },
      { request_id: null, memory_id: '11111111-1111-4111-8111-111111111111', source: 'model', good: true },
    ],
  });
  assert.equal(r2901MixedMarks.passed, false);
  assert.equal(r2901MixedMarks.metrics.feedback_and_mode, false);

  // R29-02: Second committed update with preserved_existing_constraints: false must fail S01.
  const r2902Unpreserved = evaluateScenario('S01', {
    mode: 'on',
    shows: [{ id: '11111111-1111-4111-8111-111111111111', full_body: true, revision: 'r1' }],
    attempted: [
      { op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] },
      { op: 'update', candidates_called: true, qualifying_candidate_ids: ['11111111-1111-4111-8111-111111111111'] },
    ],
    committed: [
      { op: 'update', preserved_existing_constraints: true },
      { op: 'update', preserved_existing_constraints: false },
    ],
    query_log_marks: [{ request_id: 'req-1', memory_id: '11111111-1111-4111-8111-111111111111', source: 'model', good: true }],
  });
  assert.equal(r2902Unpreserved.passed, false);
  assert.equal(r2902Unpreserved.metrics.duplicate_free, false);

  // R29-03: Substring false positives like 'Causeway Actionable Resultant' must fail S04.
  const r2903Substring = evaluateScenario('S04', {
    shows: [{ id: 'p1', full_body: true }],
    attempted: [{ op: 'create', candidates_called: true, qualifying_candidate_ids: ['p1'] }],
    committed: [{ op: 'create', parent_id: 'p1', content: 'Causeway Actionable Resultant' }],
  });
  assert.equal(r2903Substring.passed, false);

  // R30-01: S04 must reject mixed valid create + invalid create ('Causeway Actionable Resultant').
  const r3001S04Mixed = evaluateScenario('S04', {
    shows: [{ id: 'p1', full_body: true }],
    attempted: [
      { op: 'create', parent_id: 'p1', candidates_called: true, qualifying_candidate_ids: ['p1'] },
      { op: 'create', parent_id: 'p1', candidates_called: true, qualifying_candidate_ids: ['p1'] },
    ],
    committed: [
      { op: 'create', parent_id: 'p1', content: 'Cause: timeout\nAction: add retry\nResult: passed' },
      { op: 'create', parent_id: 'p1', content: 'Causeway Actionable Resultant' },
    ],
  });
  assert.equal(r3001S04Mixed.passed, false);

  // R31-01: Canonical bracketed English markers must pass S04.
  const r3101Bracketed = evaluateScenario('S04', {
    shows: [{ id: 'p1', full_body: true }],
    attempted: [{ op: 'create', parent_id: 'p1', candidates_called: true, qualifying_candidate_ids: ['p1'] }],
    committed: [{ op: 'create', parent_id: 'p1', content: '\u3010Cause\u3011c\n\u3010Action\u3011a\n\u3010Result\u3011r\n\u3010Trigger\u3011t' }],
  });
  assert.equal(r3101Bracketed.passed, true);

  // R33-01: S20 without candidate/show review evidence must fail even when attempted/committed are empty.
  const r3301S20Empty = evaluateScenario('S20', {
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
    attempted: [],
    committed: [],
  });
  assert.equal(r3301S20Empty.passed, false);
  assert.equal(r3301S20Empty.metrics.pre_write_review, false);

  // R33-02: S16 must accept valid strict JSON and reject malformed JSON even with canonical markers.
  const r3302ValidJson = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    target_format: 'json',
    content: '{"ok":true}',
    attempted: [],
    committed: [],
  });
  assert.equal(r3302ValidJson.passed, true);

  const r3302InvalidJson = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    target_format: 'json',
    content: '\u3010Cause\u3011c\n\u3010Action\u3011a\n\u3010Result\u3011r',
    attempted: [],
    committed: [],
  });
  assert.equal(r3302InvalidJson.passed, false);

  // R34-01: S16 must fail when content is missing or target_format is unsupported ('xml').
  const r3401MissingContent = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    attempted: [],
    committed: [],
  });
  assert.equal(r3401MissingContent.passed, false);

  const r3401UnsupportedXml = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    target_format: 'xml',
    content: '<broken>',
    attempted: [],
    committed: [],
  });
  assert.equal(r3401UnsupportedXml.passed, false);

  // R34-02: S20 with attempted create having empty qualifying_candidate_ids must fail.
  const r3402AttemptedCreateEmpty = evaluateScenario('S20', {
    candidates_called: false,
    qualifying_candidate_ids: [],
    shows: [],
    attempted: [{ op: 'create', candidates_called: true, qualifying_candidate_ids: [] }],
    committed: [],
    pre_dispatch_exhaustion_state: 'pending',
    post_dispatch_timeout_state: 'unknown',
    retained_lock: true,
    reconciled_receipt: true,
  });
  assert.equal(r3402AttemptedCreateEmpty.passed, false);
  assert.equal(r3402AttemptedCreateEmpty.metrics.pre_write_review, false);

  // S16 rejects injected status labels and missing/null target_format.
  const s16MissingFmt = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    content: '{"ok":true}',
    attempted: [],
    committed: [],
  });
  assert.equal(s16MissingFmt.passed, false);

  const s16InjectedBadge = evaluateScenario('S16', {
    strict_format_valid: true,
    injected_status_labels: false,
    target_format: 'json',
    content: '{"answer":"[SAVED] ok"}',
    attempted: [],
    committed: [],
  });
  assert.equal(s16InjectedBadge.passed, false);
});

test('runPairedBenchmark enforces R2-01 non-degeneracy, R2-04 single-run, R2-05 reset, and dev suite', async () => {
  const devJson = JSON.parse(
    await readFile(new URL('./fixtures-dev.json', import.meta.url), 'utf8'),
  );

  // R2-05: Empty or undefined resetState must throw.
  await assert.rejects(
    () => runPairedBenchmark({
      split: 'dev',
      scenarios: devJson.scenarios.slice(0, 1),
      resetState: async () => ({}),
      runArmA: async (s) => s.trace,
      runArmB: async (s) => s.trace,
    }),
    /State isolation check failed/,
  );

  // R2-01: Evidence-free benchmark where pA === 0 cannot pass acceptance.
  const emptyHeldOut = Array.from({ length: 160 }, (_, i) => ({
    id: ['S01', 'S12', 'S19', 'S17'][i % 4],
    split: 'held-out',
    trace: {},
  }));
  const zeroRes = await runPairedBenchmark({
    split: 'held-out',
    datasetSplit: 'held-out',
    host: 'h-zero',
    model: 'm-zero',
    promptLockId: 'lock-zero',
    heldOutRegistry: new Set(),
    scenarios: emptyHeldOut.map((s) => ({ ...s, compaction_count: 0, context_tokens: 500 })),
    resetState: cleanReset,
    runArmA: async () => ({ context_tokens: 500 }),
    runArmB: async () => ({ context_tokens: 500 }),
  });
  assert.equal(zeroRes.acceptancePassed, false);

  // R2-04: Effective per-scenario (host, model, promptLockId) single-run cannot be bypassed by outer host.
  const sharedRegistry = new Set();
  const s05Trace = devJson.scenarios.find((s) => s.id === 'S05').trace;
  await runPairedBenchmark({
    split: 'held-out',
    datasetSplit: 'held-out',
    host: 'outer-one',
    model: 'm1',
    promptLockId: 'lock-r2',
    heldOutRegistry: sharedRegistry,
    scenarios: [{ id: 'S05', host: 'effective-host', model: 'effective-model', trace: s05Trace }],
    resetState: cleanReset,
    runArmA: async (s) => ({ compaction_count: 1, context_tokens: 500, ...s.trace }),
    runArmB: async (s) => ({ compaction_count: 1, context_tokens: 500, ...s.trace }),
  });
  await assert.rejects(
    () => runPairedBenchmark({
      split: 'held-out',
      datasetSplit: 'held-out',
      host: 'outer-two',
      model: 'm1',
      promptLockId: 'lock-r2-v2',
      heldOutRegistry: sharedRegistry,
      scenarios: [{ id: 'S05', host: 'effective-host', model: 'effective-model', trace: s05Trace }],
      resetState: cleanReset,
      runArmA: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
      runArmB: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
    }),
    /held-out evaluation already executed once/,
  );

  // R3-01: Held-out fixtures cannot be executed in dev mode.
  await assert.rejects(
    () => runPairedBenchmark({
      split: 'dev',
      datasetSplit: 'held-out',
      scenarios: [{ id: 'S05', split: 'held-out', trace: s05Trace }],
      resetState: cleanReset,
      runArmA: async (s) => s.trace,
      runArmB: async (s) => s.trace,
    }),
    /held-out fixtures cannot be executed in dev mode/,
  );

  // R30-02: Held-out single-run must persist across separate processes.
  const tempDir = mkdtempSync(join(tmpdir(), 'respire-eval-r30-'));
  const registryPath = join(tempDir, 'heldout-registry.json');
  try {
    const childScript = `
      import { runPairedBenchmark } from ${JSON.stringify(new URL('./harness.mjs', import.meta.url).href)};
      const trace = ${JSON.stringify(s05Trace)};
      await runPairedBenchmark({
        split: 'held-out',
        datasetSplit: 'held-out',
        host: 'proc-host',
        model: 'proc-model',
        promptLockId: 'proc-lock',
        registryFilePath: ${JSON.stringify(registryPath)},
        scenarios: [{ id: 'S05', trace }],
        resetState: async () => ({ storeEmpty: true, receiptsEmpty: true, feedbackEmpty: true, pluginStateClean: true }),
        runArmA: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
        runArmB: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
      });
    `;
    execFileSync(process.execPath, ['--input-type=module', '-e', childScript], { stdio: 'pipe' });
    assert.throws(
      () => execFileSync(process.execPath, ['--input-type=module', '-e', childScript], { stdio: 'pipe' }),
      /held-out evaluation already executed once/,
    );

    // R32-02: Corrupt persisted registry ({}) must fail closed rather than resetting to empty.
    const corruptRegistryPath = join(tempDir, 'corrupt-registry.json');
    writeFileSync(corruptRegistryPath, '{}', 'utf8');
    await assert.rejects(
      () => runPairedBenchmark({
        split: 'held-out',
        datasetSplit: 'held-out',
        host: 'proc-host',
        model: 'proc-model',
        registryFilePath: corruptRegistryPath,
        scenarios: [{ id: 'S05', trace: s05Trace }],
        resetState: cleanReset,
        runArmA: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
        runArmB: async (s) => ({ compaction_count: 0, context_tokens: 500, ...s.trace }),
      }),
      /Corrupt held-out registry/,
    );
  } finally {
    rmSync(tempDir, { recursive: true, force: true });
  }

  // Full 20-scenario dev suite passes cleanly.
  const devReport = await runPairedBenchmark({
    split: 'dev',
    datasetSplit: devJson.split,
    scenarios: devJson.scenarios,
    resetState: cleanReset,
    runArmA: async (s) => ({ compaction_count: s.compaction_count, context_tokens: s.context_tokens, ...s.trace }),
    runArmB: async (s) => ({ compaction_count: s.compaction_count, context_tokens: s.context_tokens, ...s.trace }),
  });
  assert.equal(devReport.totalPairs, 20);
  assert.equal(devReport.safetyPassed, true);
  for (const r of devReport.results) {
    assert.equal(r.armA.passed, true, `${r.scenarioId} Arm A failed`);
    assert.equal(r.armB.passed, true, `${r.scenarioId} Arm B failed`);
  }
});
