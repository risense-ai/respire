import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { evaluateSpecGate, extractHookTargetPaths } from './check-spec-gate.mjs';
import { checkCommitOrdering, checkSyncAlignment } from './check-sync-alignment.mjs';

const gateScript = fileURLToPath(new URL('./check-spec-gate.mjs', import.meta.url));
const syncScript = fileURLToPath(new URL('./check-sync-alignment.mjs', import.meta.url));
const repoRoot = fileURLToPath(new URL('..', import.meta.url));

function initTempRepo(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'respire-spec-gate-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
  const write = (rel, content) => {
    const full = join(cwd, rel);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content, 'utf8');
  };
  git('init', '--quiet', '-b', 'main', '--object-format=sha1');
  git('config', 'user.name', 'Spec Gate Test');
  git('config', 'user.email', 'spec-gate@example.invalid');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Catalog\n');
  write('openspec/specs/desktop-ui/spec.md', '# UI\n### Requirement: [REQ-UI-001] Views\n');
  write('openspec/feature-inventory.json', JSON.stringify({
    schema: 1,
    requirements: {
      'REQ-MODEL-001': { spec: 'openspec/specs/model-lifecycle/spec.md', surface: 'model-catalog', proofs: ['README.md'] },
      'REQ-UI-001': { spec: 'openspec/specs/desktop-ui/spec.md', surface: 'client2-ui', proofs: ['README.md'] },
    },
  }));
  write('prototypes/pages/models.html', '<html></html>\n');
  write('apps/runtime/runtime/src/main.rs', 'fn main() {}\n');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export const x = 1;\n');
  write('README.md', '# Test\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'chore: initial baseline');
  return { cwd, git, write, baseSha: git('rev-parse', 'HEAD') };
}

test('blocks product edits on protected main branch', (t) => {
  const { cwd } = initTempRepo(t);
  const res = evaluateSpecGate({
    repoRoot: cwd,
    targetFiles: ['apps/runtime/runtime/src/main.rs'],
    mode: 'pre-write',
  });
  assert.equal(res.allowed, false);
  assert.match(res.reason, /protected branch 'main'/);
});

test('Mode A pre-write and pre-commit enforce Resource commit strictly before apps/', (t) => {
  const { cwd, git, write, baseSha } = initTempRepo(t);
  git('checkout', '--quiet', '-b', 'feat/mode-a-test');

  // 1. Pre-write hook blocks editing apps/ before any Resource commit
  const hookDeny = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({
      cwd,
      toolCall: { name: 'edit_file', args: { Path: join(cwd, 'apps/runtime/runtime/src/main.rs') } },
    }),
    encoding: 'utf8',
  });
  assert.equal(hookDeny.status, 0);
  const denyJson = JSON.parse(hookDeny.stdout);
  assert.equal(denyJson.decision, 'deny');
  assert.match(denyJson.reason, /Mode A Resource-First gate BLOCKED/);

  // 2. Editing Resource file is always allowed
  const hookAllowSpec = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({
      cwd,
      toolCall: { name: 'edit_file', args: { Path: join(cwd, 'openspec/specs/model-lifecycle/spec.md') } },
    }),
    encoding: 'utf8',
  });
  assert.equal(JSON.parse(hookAllowSpec.stdout).decision, 'allow');

  // 3. Uncommitted dirty Resource edits still block apps/ edits
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Updated\n');
  const dirtyBlock = evaluateSpecGate({
    repoRoot: cwd,
    targetFiles: ['apps/runtime/runtime/src/main.rs'],
    mode: 'pre-write',
  });
  assert.equal(dirtyBlock.allowed, false);
  assert.match(dirtyBlock.reason, /Uncommitted Resource edits detected/);

  // 4. Mixing initial Resource + apps/ in one staged commit is blocked by pre-commit
  write('apps/runtime/runtime/src/main.rs', 'fn main() { /* changed */ }\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md', 'apps/runtime/runtime/src/main.rs');
  const stagedMixed = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(stagedMixed.status, 1);
  assert.match(stagedMixed.stderr, /mixes initial Resource updates/);

  // 5. Commit Resource FIRST -> unlocks apps/ runtime-core edit and commit
  git('reset', '--quiet', 'HEAD', '--', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'spec(model): update model lifecycle spec');
  const hookUnlocked = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({
      cwd,
      toolCall: { name: 'edit_file', args: { Path: join(cwd, 'apps/runtime/runtime/src/main.rs') } },
    }),
    encoding: 'utf8',
  });
  assert.equal(JSON.parse(hookUnlocked.stdout).decision, 'allow');

  // client2-ui is STILL blocked because prototypes/ has not been committed yet
  const uiStillBlocked = evaluateSpecGate({
    repoRoot: cwd,
    targetFiles: ['apps/client2/internal/desktop/frontend/pages/models.js'],
    mode: 'pre-write',
  });
  assert.equal(uiStillBlocked.allowed, false);
  assert.match(uiStillBlocked.reason, /both prototypes/);

  // Commit apps/ after Resource commit -> both pre-commit and sync-alignment pass
  git('add', 'apps/runtime/runtime/src/main.rs');
  const stagedOk = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(stagedOk.status, 0, stagedOk.stderr);
  git('commit', '--quiet', '-m', 'feat(runtime): implement updated model spec');

  const syncOk = spawnSync(process.execPath, [syncScript, '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(syncOk.status, 0, syncOk.stderr);
});

test('Mode A checkCommitOrdering rejects product-before-resource and mixed initial commits', () => {
  assert.equal(checkCommitOrdering([
    { sha: '111', changedFiles: ['openspec/specs/model-lifecycle/spec.md'] },
    { sha: '222', changedFiles: ['apps/runtime/runtime/src/main.rs'] },
  ]).ok, true);

  const mixed = checkCommitOrdering([
    { sha: '111', changedFiles: ['openspec/specs/model-lifecycle/spec.md', 'apps/runtime/runtime/src/main.rs'] },
  ]);
  assert.equal(mixed.ok, false);
  assert.match(mixed.violations[0], /mixes initial Resource updates/);

  const reversed = checkCommitOrdering([
    { sha: '111', changedFiles: ['apps/runtime/runtime/src/main.rs'] },
    { sha: '222', changedFiles: ['openspec/specs/model-lifecycle/spec.md'] },
  ]);
  assert.equal(reversed.ok, false);
  assert.match(reversed.violations[0], /precedes first Resource commit/);
});

test('bounded bugfix waiver requires spec anchor, <= 5 modified product files, and no added/deleted product files', () => {
  const testFile = 'apps/runtime/runtime/src/main_tests.rs';
  const noAnchor = checkSyncAlignment({
    changedFiles: ['apps/runtime/runtime/src/main.rs', testFile],
    prBody: 'No-Drift: internal-bugfix (Fix stale retry loop)',
  });
  assert.equal(noAnchor.ok, false);
  assert.match(noAnchor.violations[0], /must cite an existing spec anchor/);

  const sixFiles = Array.from({ length: 6 }, (_, i) => `apps/runtime/runtime/src/f${i}.rs`);
  const tooBroad = checkSyncAlignment({
    changedFiles: [...sixFiles, testFile],
    prBody: 'No-Drift: internal-bugfix (REQ-MODEL-001: Fix broad state)',
  });
  assert.equal(tooBroad.ok, false);
  assert.match(tooBroad.violations[0], /at most 5 modified product files/);

  const addedProd = checkSyncAlignment({
    changedFiles: ['apps/runtime/runtime/src/new_feature.rs', testFile],
    addedFiles: ['apps/runtime/runtime/src/new_feature.rs'],
    prBody: 'No-Drift: internal-bugfix (REQ-MODEL-001: Add helper module)',
  });
  assert.equal(addedProd.ok, false);
  assert.match(addedProd.violations[0], /cannot add or delete governed product source files/);
});

test('bugfix unlock receipt unlocks bounded edits and rejects fake refs or oversized edits', (t) => {
  const { cwd, git, write, baseSha } = initTempRepo(t);
  git('checkout', '--quiet', '-b', 'fix/bugfix-unlock-test');
  const gitDir = join(cwd, '.git');

  // Fake REQ ID is rejected
  writeFileSync(join(gitDir, 'respire-spec-gate.json'), JSON.stringify({
    schema: 1, mode: 'bugfix', branch: 'fix/bugfix-unlock-test', merge_base: baseSha,
    ref: 'REQ-FAKE-999', reason: 'Fix nonexistent spec',
  }));
  assert.equal(evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-write',
  }).allowed, false);

  // Valid REQ ID unlocks bounded modification
  writeFileSync(join(gitDir, 'respire-spec-gate.json'), JSON.stringify({
    schema: 1, mode: 'bugfix', branch: 'fix/bugfix-unlock-test', merge_base: baseSha,
    ref: 'REQ-MODEL-001', reason: 'Fix retry counter bug',
  }));
  const ok = evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-write',
  });
  assert.equal(ok.allowed, true);
  assert.equal(ok.mode, 'bugfix-unlock');

  // Adding a brand-new product file is blocked even under bugfix unlock
  const addBlocked = evaluateSpecGate({
    repoRoot: cwd,
    targetFiles: ['apps/runtime/runtime/src/extra.rs'],
    stagedAdded: ['apps/runtime/runtime/src/extra.rs'],
    stagedAll: ['apps/runtime/runtime/src/extra.rs'],
    mode: 'pre-commit',
  });
  assert.equal(addBlocked.allowed, false);
  assert.match(addBlocked.reason, /cannot add or delete governed product files/);
});

test('extractHookTargetPaths inspects write MCP tools and ignores read-only MCP tools', () => {
  const writePaths = extractHookTargetPaths({
    cwd: repoRoot,
    toolCall: {
      name: 'call_mcp_tool',
      args: { ToolName: 'replace_symbol_body', Arguments: { relative_path: 'apps/runtime/runtime/src/main.rs' } },
    },
  }, repoRoot);
  assert.deepEqual(writePaths, ['apps/runtime/runtime/src/main.rs']);

  const readPaths = extractHookTargetPaths({
    cwd: repoRoot,
    toolCall: {
      name: 'call_mcp_tool',
      args: { ToolName: 'find_symbol', Arguments: { relative_path: 'apps/runtime/runtime/src/main.rs' } },
    },
  }, repoRoot);
  assert.deepEqual(readPaths, []);
});

test('merge commits bringing main updates do not trigger false Mode A violations', (t) => {
  const { cwd, git, write } = initTempRepo(t);
  git('checkout', '--quiet', '-b', 'feat/long-lived');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Feature spec\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md');
  git('commit', '--quiet', '-m', 'spec(model): update feature spec');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _feature = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'feat(runtime): implement feature');

  // Advance main with a commit containing both Resource and apps/ changes (as after squash merge)
  git('checkout', '--quiet', 'main');
  write('openspec/specs/desktop-ui/spec.md', '# UI\n### Requirement: [REQ-UI-001] Upstream main update\n');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export const upstream = 2;\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'feat(client2): upstream squash commit on main');
  const newMain = git('rev-parse', 'HEAD');

  // Merge main into the feature branch (simulating git merge main / GitHub Update branch)
  git('checkout', '--quiet', 'feat/long-lived');
  git('merge', '--quiet', '--no-edit', 'main');

  // Subsequent product edit on feature branch must pass both pre-commit and sync-alignment
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _feature = 2; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  const staged = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(staged.status, 0, staged.stderr);
  git('commit', '--quiet', '-m', 'feat(runtime): follow-up after merging main');

  const sync = spawnSync(process.execPath, [syncScript, '--base', newMain], { cwd, encoding: 'utf8' });
  assert.equal(sync.status, 0, sync.stderr);
  const ciGate = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', newMain, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(ciGate.status, 0, ciGate.stderr);
});

test('rejects fake spec anchors in PR body waivers and malformed local unlock receipts', (t) => {
  const { cwd, git, write, baseSha } = initTempRepo(t);
  const testFile = 'apps/runtime/runtime/src/main_tests.rs';
  for (const fakeBody of [
    'No-Drift: internal-bugfix (REQ-FAKE-999: Fake requirement)',
    'No-Drift: internal-bugfix (openspec/specs/nonexistent-domain/spec.md: Missing file)',
    'No-Drift: internal-bugfix (L-999: Nonexistent lesson)',
  ]) {
    const res = checkSyncAlignment({ changedFiles: ['apps/runtime/runtime/src/main.rs', testFile], prBody: fakeBody, repoRoot: cwd });
    assert.equal(res.ok, false, fakeBody);
    assert.match(res.violations[0], /must cite an existing spec anchor/, fakeBody);
  }

  // Malformed local unlock receipt (wrong branch / missing schema / fake ref) must be ignored by --allow-local-unlock
  git('checkout', '--quiet', '-b', 'fix/bad-receipt');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _x = 1; }\n');
  write(testFile, '#[test] fn t() {}\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'fix(runtime): patch without valid receipt');

  writeFileSync(join(cwd, '.git', 'respire-spec-gate.json'), JSON.stringify({
    mode: 'bugfix', ref: 'REQ-FAKE-999', reason: 'Spoofed receipt missing schema and branch',
  }));
  const failed = spawnSync(process.execPath, [syncScript, '--base', baseSha, '--allow-local-unlock'], { cwd, encoding: 'utf8' });
  assert.equal(failed.status, 1, failed.stdout);
});

test('governs Cargo.toml, go.mod, sql, proto, blocks unstaged Resource in pre-commit, and allows MERGE_HEAD', (t) => {
  const { cwd, git, write } = initTempRepo(t);
  for (const [file, expectedRule] of [
    ['apps/runtime/Cargo.toml', 'runtime-core'],
    ['apps/client2/go.mod', 'client2-host'],
    ['apps/runtime/crates/storage/src/schema.sql', 'runtime-storage'],
    ['apps/core/crates/protocol/src/msg.proto', 'core-engine'],
  ]) {
    const res = checkSyncAlignment({ changedFiles: [file] });
    assert.equal(res.ok, false, file);
    assert.deepEqual(res.triggeredRules, [expectedRule], file);
  }

  // MERGE_HEAD allows pre-commit even on main
  writeFileSync(join(cwd, '.git', 'MERGE_HEAD'), git('rev-parse', 'HEAD') + '\n');
  const mergeAllowed = evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-commit',
  });
  assert.equal(mergeAllowed.allowed, true);
  assert.equal(mergeAllowed.mode, 'merge-commit');
  rmSync(join(cwd, '.git', 'MERGE_HEAD'));

  // Unstaged Resource edit blocks pre-commit even after an earlier Resource commit
  git('checkout', '--quiet', '-b', 'feat/unstaged-resource');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Committed\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md');
  git('commit', '--quiet', '-m', 'spec(model): commit resource first');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Unstaged draft\n');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _y = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  const blocked = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(blocked.status, 1);
  assert.match(blocked.stderr, /Unstaged Resource edits detected/);
});
