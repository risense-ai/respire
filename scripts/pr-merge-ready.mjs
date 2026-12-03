#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';

const graphqlReviewer = 'asura-reviewer';
const restReviewer = 'asura-reviewer[bot]';
const shaPattern = /^[0-9a-f]{40}$/;

export function parseAuditVerdict(body) {
  if (typeof body !== 'string') return null;
  const markers = body.match(/<!--\s*respire-verdict:[\s\S]*?-->/g);
  if (markers?.length !== 1) return null;
  const match = /^<!-- respire-verdict: (PASS|FAIL) head=([0-9a-f]{40}) -->$/.exec(markers[0]);
  return match ? { verdict: match[1], head: match[2] } : null;
}

export function classifyUnresolvedThreads(threads, head) {
  if (!Array.isArray(threads) || !shaPattern.test(head)) throw new Error('Invalid thread list or HEAD');
  const result = { stale: [], current: [], human: [] };
  for (const thread of threads) {
    if (typeof thread?.isResolved !== 'boolean' || typeof thread.id !== 'string') throw new Error('Invalid review thread');
    if (thread.isResolved) continue;
    const first = thread.comments?.nodes?.[0];
    if (!first || typeof first.body !== 'string' || !first.author?.login) throw new Error('Unreadable first thread comment');
    const markers = [...first.body.matchAll(/<!-- pr-audit-inline:([0-9a-f]{7,40}):[^\r\n]*? -->/g)];
    if (first.author.login !== graphqlReviewer || markers.length !== 1) result.human.push(thread.id);
    else result[head.startsWith(markers[0][1]) ? 'current' : 'stale'].push(thread.id);
  }
  return result;
}

export function evaluateMergeReadiness({ head, checks, comments, threads }) {
  const reasons = [];
  if (!shaPattern.test(head)) reasons.push('Missing or invalid HEAD SHA');
  const gates = Array.isArray(checks) ? checks.filter(check => (check?.name ?? check?.context) === 'ci-gate') : [];
  if (!gates.length || !gates.every(check => check.__typename === 'CheckRun'
    ? check.status === 'COMPLETED' && check.conclusion === 'SUCCESS'
    : check.__typename === 'StatusContext' && check.state === 'SUCCESS')) reasons.push('ci-gate is not passing');
  if (!Array.isArray(comments) || comments.some(comment =>
    typeof comment?.body !== 'string' || typeof comment.user?.login !== 'string' || !comment.user.login)) {
    throw new Error('Unreadable PR comments');
  }
  const audits = comments.filter(comment => comment?.user?.login === restReviewer);
  const latest = audits.at(-1);
  const verdict = parseAuditVerdict(latest?.body);
  if (verdict?.verdict !== 'PASS' || verdict.head !== head) reasons.push('Latest asura-reviewer PASS does not match HEAD');
  const unresolved = classifyUnresolvedThreads(threads, head);
  if (Object.values(unresolved).some(ids => ids.length)) reasons.push('Unresolved review threads remain');
  return { ready: reasons.length === 0, reasons, ...unresolved };
}

function gh(args) {
  return JSON.parse(execFileSync('gh', args, { encoding: 'utf8', windowsHide: true }));
}

function readState(pr, repo) {
  const metadata = gh(['pr', 'view', pr, '--repo', repo, '--json', 'headRefOid,statusCheckRollup,state,isDraft']);
  if (metadata.state !== 'OPEN' || metadata.isDraft !== false) throw new Error('PR must be open and ready for review');
  const commentPages = gh(['api', `repos/${repo}/issues/${pr}/comments?per_page=100`, '--paginate', '--slurp']);
  if (!Array.isArray(commentPages) || !commentPages.every(Array.isArray)) throw new Error('Unreadable comment pages');
  const [owner, name] = repo.split('/');
  const query = `query($owner:String!,$name:String!,$number:Int!,$endCursor:String) {
    repository(owner:$owner,name:$name) { pullRequest(number:$number) {
      reviewThreads(first:100,after:$endCursor) { nodes {
        id isResolved comments(first:1) { nodes { author { login } body } }
      } pageInfo { hasNextPage endCursor } }
    } }
  }`;
  const pages = gh(['api', 'graphql', '--paginate', '--slurp', '-f', `query=${query}`,
    '-f', `owner=${owner}`, '-f', `name=${name}`, '-F', `number=${pr}`]);
  if (!Array.isArray(pages) || !pages.length) throw new Error('Unreadable review thread pages');
  const threads = pages.flatMap(page => {
    const connection = page.data?.repository?.pullRequest?.reviewThreads;
    if (page.errors || !Array.isArray(connection?.nodes) || typeof connection.pageInfo?.hasNextPage !== 'boolean') {
      throw new Error('Incomplete review thread response');
    }
    return connection.nodes;
  });
  if (pages.at(-1).data.repository.pullRequest.reviewThreads.pageInfo.hasNextPage) throw new Error('Truncated review threads');
  return { head: metadata.headRefOid, checks: metadata.statusCheckRollup, comments: commentPages.flat(), threads };
}

function run(args) {
  const pr = args.shift();
  if (!/^[1-9]\d*$/.test(pr ?? '')) throw new Error('Usage: pr-merge-ready.mjs <pr-number> [--repo owner/name] [--resolve-stale-audit] [--merge]');
  let repo, resolveStale = false, merge = false;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--repo') {
      repo = args[++i];
      if (!repo || repo.startsWith('-')) throw new Error('--repo requires owner/name');
    }
    else if (args[i] === '--resolve-stale-audit') resolveStale = true;
    else if (args[i] === '--merge') merge = true;
    else throw new Error(`Unknown argument: ${args[i]}`);
  }
  repo ??= gh(['repo', 'view', '--json', 'nameWithOwner']).nameWithOwner;
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error('Invalid repository');
  let state = readState(pr, repo);
  let result = evaluateMergeReadiness(state);
  if (resolveStale && result.stale.length) {
    const previousHead = state.head;
    for (const id of result.stale) {
      state = readState(pr, repo);
      if (state.head !== previousHead) throw new Error('PR HEAD changed before thread resolution');
      const latest = evaluateMergeReadiness(state);
      if (!latest.stale.includes(id)) throw new Error('Thread is no longer a stale audit');
      const withoutStale = evaluateMergeReadiness({ ...state,
        threads: state.threads.filter(thread => !latest.stale.includes(thread.id)) });
      if (!withoutStale.ready) throw new Error(withoutStale.reasons.join('; '));
      // GitHub has no atomic HEAD condition for thread resolution; recheck before each write.
      const response = gh(['api', 'graphql', '-f', 'query=mutation($id:ID!) { resolveReviewThread(input:{threadId:$id}) { thread { id isResolved } } }', '-f', `id=${id}`]);
      if (response.errors || response.data?.resolveReviewThread?.thread?.isResolved !== true) throw new Error('Thread resolution failed');
    }
    state = readState(pr, repo);
    if (state.head !== previousHead) throw new Error('PR HEAD changed during thread resolution');
    result = evaluateMergeReadiness(state);
  }
  if (!result.ready) throw new Error(result.reasons.join('; '));
  console.log(`PR #${pr} is ready at ${state.head}`);
  if (merge) execFileSync('gh', ['pr', 'merge', pr, '--repo', repo, '--squash', '--delete-branch',
    '--match-head-commit', state.head], { stdio: 'inherit', windowsHide: true });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { run(process.argv.slice(2)); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
