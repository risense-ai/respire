import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { classifyUnresolvedThreads, evaluateMergeReadiness, parseAuditVerdict } from './pr-merge-ready.mjs';

const head = 'a'.repeat(40);
const old = 'b'.repeat(40);
const pass = sha => `<!-- respire-verdict: PASS head=${sha} -->`;
const comment = (body, login = 'asura-reviewer[bot]') => ({ body, user: { login } });
const thread = (id, sha, login = 'asura-reviewer', isResolved = false) => ({
  id, isResolved, comments: { nodes: [{ author: { login }, body: `<!-- pr-audit-inline:${sha}:finding -->` }] },
});
const state = overrides => ({ head, checks: [{ __typename: 'CheckRun', name: 'ci-gate', status: 'COMPLETED', conclusion: 'SUCCESS' }],
  comments: [comment(pass(head))], threads: [], ...overrides });

test('verdict parser requires one exact marker with a full SHA', () => {
  assert.deepEqual(parseAuditVerdict(`Review\n${pass(head)}\nDone`), { verdict: 'PASS', head });
  assert.deepEqual(parseAuditVerdict(`<!-- respire-verdict: FAIL head=${head} -->`), { verdict: 'FAIL', head });
  for (const body of [undefined, '', 'PASS', pass(head.slice(0, 7)), pass(head.toUpperCase()),
    pass(head) + pass(old), `<!-- respire-verdict: CONDITIONAL head=${head} -->`,
    `<!-- respire-verdict: PASS head=${head} extra -->`]) assert.equal(parseAuditVerdict(body), null);
});

test('only old bot audit threads qualify for resolution', () => {
  const threads = [thread('old', old.slice(0, 7)), thread('new', head.slice(0, 7)),
    thread('full', head), thread('human', old.slice(0, 7), 'maintainer'),
    thread('done', old.slice(0, 7), 'asura-reviewer', true), thread('bad', 'invalid')];
  assert.deepEqual(classifyUnresolvedThreads(threads, head), {
    stale: ['old'], current: ['new', 'full'], human: ['human', 'bad'],
  });
  threads[0].comments.nodes.push({ author: { login: 'maintainer' }, body: 'Reply' });
  assert.deepEqual(classifyUnresolvedThreads(threads, head).stale, ['old']);
  threads[0].comments.nodes[0].body += `\n<!-- pr-audit-inline:${head.slice(0, 7)}:other -->`;
  assert.ok(classifyUnresolvedThreads(threads, head).human.includes('old'));
});

test('unknown or incomplete thread state fails closed', () => {
  for (const threads of [null, {}, [null], [{ id: 'x' }], [{ id: 'x', isResolved: false }],
    [{ id: 'x', isResolved: false, comments: { nodes: [] } }],
    [{ id: 'x', isResolved: false, comments: { nodes: [{ body: 'audit', author: null }] } }]]) {
    assert.throws(() => classifyUnresolvedThreads(threads, head));
  }
  assert.throws(() => classifyUnresolvedThreads([], 'short'));
});

test('matching PASS and successful gate with no open threads is ready', () => {
  assert.equal(evaluateMergeReadiness(state()).ready, true);
  assert.equal(evaluateMergeReadiness(state({ threads: [thread('closed', head, 'maintainer', true)] })).ready, true);
  assert.equal(evaluateMergeReadiness(state({ checks: [{ __typename: 'StatusContext', context: 'ci-gate', state: 'SUCCESS' }] })).ready, true);
});

test('missing, failed, pending, skipped, or ambiguous gates block readiness', () => {
  for (const checks of [null, [], [{}], [{ name: 'other', conclusion: 'SUCCESS' }],
    [{ name: 'ci-gate', conclusion: 'SUCCESS' }],
    [{ __typename: 'CheckRun', name: 'ci-gate', status: 'IN_PROGRESS', conclusion: 'SUCCESS' }],
    ...['FAILURE', 'SKIPPED', 'NEUTRAL', null].map(conclusion => [
      { __typename: 'CheckRun', name: 'ci-gate', status: 'COMPLETED', conclusion },
    ]), [...state().checks, { __typename: 'StatusContext', context: 'ci-gate', state: 'PENDING' }]]) {
    assert.equal(evaluateMergeReadiness(state({ checks })).ready, false);
  }
});

test('latest bot comment must pass the current HEAD, and human PASS cannot authorize', () => {
  for (const comments of [[], [comment(pass(head), 'maintainer')], [comment(pass(head), 'asura-reviewer')], [comment(pass(old))],
    [comment(pass(head)), comment('Still reviewing')],
    [comment(pass(head)), comment(`<!-- respire-verdict: FAIL head=${head} -->`)]]) {
    assert.equal(evaluateMergeReadiness(state({ comments })).ready, false);
  }
  assert.equal(evaluateMergeReadiness(state({ comments: [comment(pass(head)), comment('Hello', 'maintainer')] })).ready, true);
  assert.throws(() => evaluateMergeReadiness(state({ comments: null })));
  for (const unreadable of [null, {}, { body: pass(head) }, { user: { login: 'maintainer' } }]) {
    assert.throws(() => evaluateMergeReadiness(state({ comments: [comment(pass(head)), unreadable] })));
  }
  assert.throws(() => evaluateMergeReadiness(state({ head: '' })));
});

test('stale, current, human, and malformed unresolved threads all block until actually resolved', () => {
  for (const item of [thread('old', old), thread('new', head), thread('human', old, 'maintainer'), thread('bad', '')]) {
    const result = evaluateMergeReadiness(state({ threads: [item] }));
    assert.equal(result.ready, false);
    assert.ok(result.reasons.includes('Unresolved review threads remain'));
  }
});

function runOffline(options = {}, flags = []) {
  const fixture = { ...state(), ...options };
  const preload = `
    import childProcess from 'node:child_process';
    import { syncBuiltinESMExports } from 'node:module';
    const fixture = ${JSON.stringify(fixture)};
    let reads = 0;
    childProcess.execFileSync = (command, args) => {
      if (command !== 'gh') throw new Error('Unexpected process');
      console.log('GH_CALL ' + JSON.stringify(args));
      let response;
      if (args[0] === 'pr' && args[1] === 'view') {
        reads++;
        response = { headRefOid: reads > 1 && fixture.nextHead ? fixture.nextHead : fixture.head,
          statusCheckRollup: fixture.checks, state: 'OPEN', isDraft: false };
      } else if (args[0] === 'pr' && args[1] === 'merge') return '';
      else if (args[1]?.startsWith('repos/')) response = [fixture.comments];
      else if (args.some(arg => arg.startsWith('query=mutation'))) {
        const id = args.find(arg => arg.startsWith('id=')).slice(3);
        fixture.threads.find(thread => thread.id === id).isResolved = !fixture.mutationFails;
        response = { data: { resolveReviewThread: { thread: { id, isResolved: !fixture.mutationFails } } } };
      } else if (args[1] === 'graphql') response = [{ data: { repository: { pullRequest: {
        reviewThreads: { nodes: fixture.threads, pageInfo: { hasNextPage: Boolean(fixture.truncated), endCursor: null } }
      } } } }];
      else throw new Error('Unexpected gh request');
      return JSON.stringify(response);
    };
    syncBuiltinESMExports();
  `;
  const result = spawnSync(process.execPath, ['--import', `data:text/javascript,${encodeURIComponent(preload)}`,
    fileURLToPath(new URL('./pr-merge-ready.mjs', import.meta.url)), '199', '--repo', 'owner/repo', ...flags],
  { encoding: 'utf8', timeout: 10000, windowsHide: true });
  const calls = result.stdout.split('\n').filter(line => line.startsWith('GH_CALL '))
    .map(line => JSON.parse(line.slice(8)));
  return { ...result, calls };
}

test('offline CLI pins merge to HEAD and resolves only verified stale threads before re-reading', () => {
  for (const options of [{}, { threads: [thread('stale', old.slice(0, 7))] }]) {
    const result = runOffline(options, ['--resolve-stale-audit', '--merge']);
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.calls.at(-1), ['pr', 'merge', '199', '--repo', 'owner/repo',
      '--squash', '--delete-branch', '--match-head-commit', head]);
    const mutations = result.calls.filter(args => args.some(arg => arg.startsWith('query=mutation')));
    assert.equal(mutations.length, options.threads ? 1 : 0);
    if (options.threads) {
      assert.ok(mutations[0].includes('id=stale'));
      assert.equal(result.calls.filter(args => args[0] === 'pr' && args[1] === 'view').length, 3);
    }
  }
});

test('offline CLI refuses unsafe reads, current or human threads, missing gates and moving HEAD', () => {
  for (const options of [
    { threads: [thread('current', head)] },
    { threads: [thread('human', old, 'maintainer')] },
    { threads: [thread('stale', old)], comments: [] },
    { threads: [thread('stale', old)], checks: [] },
    { truncated: true }, { comments: null }, { comments: [comment(pass(head)), null] }, { threads: null },
    { threads: [thread('stale', old)], nextHead: old },
    { threads: [thread('stale', old)], mutationFails: true },
  ]) {
    const result = runOffline(options, ['--resolve-stale-audit', '--merge']);
    assert.notEqual(result.status, 0);
    assert.ok(!result.calls.some(args => args[0] === 'pr' && args[1] === 'merge'));
    if (!options.mutationFails) {
      assert.ok(!result.calls.some(args => args.some(arg => arg.startsWith('query=mutation'))));
    }
  }
  const readOnly = runOffline();
  assert.equal(readOnly.status, 0, readOnly.stderr);
  assert.ok(!readOnly.calls.some(args => args[1] === 'merge'));
});
