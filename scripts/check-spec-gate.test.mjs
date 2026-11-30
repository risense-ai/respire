import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { evaluateSpecGate, extractHookTargetPaths } from './check-spec-gate.mjs';
import { checkCommitOrdering, checkSyncAlignment } from './check-sync-alignment.mjs';
import { grepReqAtGitRef, inspectBranchHistory, readFileAtGitRef } from './sync-surfaces.mjs';
import './spec-gate-hook.test.mjs';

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
  write('apps/runtime/scripts/build.sh', '#!/bin/sh\necho ok\n');
  write('apps/core/vendor/lib.txt', 'vendor\n');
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
  const syncMergeBaseOk = spawnSync(process.execPath, [syncScript, '--base', baseSha, '--base-is-merge-base'], { cwd, encoding: 'utf8' });
  assert.equal(syncMergeBaseOk.status, 0, syncMergeBaseOk.stderr);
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
  assert.match(noAnchor.violations[0], /must cite an existing base spec anchor/);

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

test('extractHookTargetPaths gates unknown tools, directory/shell/patch/move/deep args, and pins embedded scan paths', (t) => {
  const { cwd, git, write } = initTempRepo(t);
  git('checkout', '--quiet', '-b', 'feat/hook-shapes');
  write('openspec/specs/model-lifecycle/spec.md', '# Dirty\n');

  // Cases that MUST extract the concrete governed file via scanning/keys (mutation-pinning scan paths)
  const pathExtractedCases = [
    ['apply_patch via patch key', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: apps/runtime/runtime/src/main.rs\n@@\n' } } } }, /Uncommitted Resource edits/],
    ['execute_shell_command via command key', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'execute_shell_command', Arguments: { command: 'echo x > apps/runtime/runtime/src/main.rs' } } } }, /Uncommitted Resource edits/],
    ['move_file via old_path/new_path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'move_file', Arguments: { old_path: 'apps/runtime/runtime/src/main.rs', new_path: 'apps/runtime/runtime/src/main2.rs' } } } }, /Uncommitted Resource edits/],
    ['split path + name keys', { cwd, toolCall: { name: 'write_file', args: { path: 'apps/runtime/runtime/src', name: 'main.rs', content: 'pwn' } } }, /Uncommitted Resource edits/],
    ['read_and_replace (no prefix allow)', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'read_and_replace', Arguments: { relative_path: 'apps/runtime/runtime/src/main.rs' } } } }, /Uncommitted Resource edits/],
    ['toolCall.arguments transport key', { cwd, toolCall: { name: 'write_file', arguments: { file_path: 'apps/runtime/runtime/src/main.rs' } } }, /Uncommitted Resource edits/],
  ];
  for (const [label, payload, expectedReason] of pathExtractedCases) {
    const res = spawnSync(process.execPath, [gateScript, '--hook-stdin'], { cwd, input: JSON.stringify(payload), encoding: 'utf8' });
    assert.equal(res.status, 0, label);
    const out = JSON.parse(res.stdout);
    assert.equal(out.decision, 'deny', `${label}: ${res.stdout}`);
    assert.match(out.reason, expectedReason, `${label}: expected path-based deny, got ${out.reason}`);
  }

  // Directory-only shell commands, cd relative escapes, unenumerated write tools, and over-deep nesting MUST fail closed
  let deepObj = { file_path: 'apps/runtime/runtime/src/main.rs' };
  for (let i = 0; i < 18; i += 1) deepObj = { nested: deepObj };
  let midDepthProduct = { file_path: 'apps/runtime/runtime/src/main.rs' };
  let midDepthDoc = { file_path: 'README.md' };
  for (let i = 0; i < 10; i += 1) {
    midDepthProduct = { nested: midDepthProduct };
    midDepthDoc = { nested: midDepthDoc };
  }
  const failClosedCases = [
    ['Bash cd apps/ dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'cd apps/runtime/runtime && echo pwn > src/main.rs' } } }, /Uncommitted Resource edits/],
    ['MCP execute_shell_command cd apps/ dir', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'execute_shell_command', Arguments: { command: 'cd apps/runtime/runtime && echo pwn > src/main.rs' } } } }, /Uncommitted Resource edits/],
    ['Bash cd exempt subdir + ../ escape (runtime)', { cwd, toolCall: { name: 'Bash', args: { command: 'cd apps/runtime/scripts && echo pwn > ../runtime/src/main.rs' } } }, /Uncommitted Resource edits/],
    ['Bash cd exempt subdir + ../ escape (core)', { cwd, toolCall: { name: 'Bash', args: { command: 'cd apps/core/vendor && echo pwn > ../crates/protocol/src/lib.rs' } } }, /Uncommitted Resource edits/],
    ['Bash cd apps/ + opaque patch', { cwd, toolCall: { name: 'Bash', args: { command: 'cd apps/runtime/runtime && patch -p1 < /tmp/x.patch' } } }, /directory or ambiguous write target/],
    ['write_file to real apps/ directory', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/runtime/src') } } }, /directory or ambiguous write target/],
    ['unenumerated top-level mutate_files', { cwd, toolCall: { name: 'mutate_files', args: { blob: 'nothing' } } }, /unverifiable write target/],
    ['opaque unverifiable MCP tool', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'custom_mutator', Arguments: { opaque: 'no-path-here' } } } }, /unverifiable write target/],
    ['depth-10 nested product write resolves (pins MAX_WALK_DEPTH=16)', { cwd, toolCall: { name: 'write_file', args: midDepthProduct } }, /Uncommitted Resource edits/],
    ['over-deep nested path exceeding walk depth', { cwd, toolCall: { name: 'write_file', args: deepObj } }, /exceeded depth limit \(16\)/],
  ];
  for (const [label, payload, expectedReason] of failClosedCases) {
    const res = spawnSync(process.execPath, [gateScript, '--hook-stdin'], { cwd, input: JSON.stringify(payload), encoding: 'utf8' });
    assert.equal(res.status, 0, label);
    const out = JSON.parse(res.stdout);
    assert.equal(out.decision, 'deny', `${label}: ${res.stdout}`);
    assert.match(out.reason, expectedReason, `${label}: got ${out.reason}`);
  }

  // Read-only shell commands, non-write tools, verified non-product writes, dotless non-product files, and client2 tests/i18n MUST allow
  const extTmpFile = join(tmpdir(), 'respire-spec-gate-ext.txt');
  const allowedCases = [
    ['Bash git status', { cwd, toolCall: { name: 'Bash', args: { command: 'git status' } } }],
    ['Bash npm test', { cwd, toolCall: { name: 'Bash', args: { command: 'npm test' } } }],
    ['Bash ls -la', { cwd, toolCall: { name: 'Bash', args: { command: 'ls -la' } } }],
    ['Bash redirect to external file', { cwd, toolCall: { name: 'Bash', args: { command: `echo hi > "${extTmpFile}"` } } }],
    ['Bash redirect to repo script', { cwd, toolCall: { name: 'Bash', args: { command: 'echo hi > scripts/foo.mjs' } } }],
    ['Bash cd exempt subdir local write', { cwd, toolCall: { name: 'Bash', args: { command: 'cd apps/runtime/scripts && echo ok > local.sh' } } }],
    ['web_fetch tool', { cwd, toolCall: { name: 'web_fetch', args: { url: 'https://example.com' } } }],
    ['Task tool', { cwd, toolCall: { name: 'Task', args: { prompt: 'inspect docs' } } }],
    ['write_file apps/runtime/LICENSE (dotless file)', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/LICENSE') } } }],
    ['write_file apps/runtime/Dockerfile (dotless file)', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/Dockerfile') } } }],
    ['write_file apps/client2 unit test', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/client2/internal/desktop/frontend/pages/models.test.js') } } }],
    ['write_file apps/client2 i18n json', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/client2/internal/i18n/en.json') } } }],
    ['depth-10 nested non-product write allowed', { cwd, toolCall: { name: 'write_file', args: midDepthDoc } }],
  ];
  for (const [label, payload] of allowedCases) {
    const res = spawnSync(process.execPath, [gateScript, '--hook-stdin'], { cwd, input: JSON.stringify(payload), encoding: 'utf8' });
    assert.equal(res.status, 0, label);
    const out = JSON.parse(res.stdout);
    assert.equal(out.decision, 'allow', `${label}: expected allow, got ${res.stdout}`);
  }

  // apps/client2 embedded path extraction MUST NOT truncate to apps/cli and MUST trigger client2-ui
  const cpTargets = extractHookTargetPaths({
    cwd,
    toolCall: { name: 'Bash', args: { command: 'cp apps/runtime/runtime/src/main.rs apps/client2/internal/desktop/frontend/pages/models.js' } },
  }, cwd);
  assert.deepEqual(
    cpTargets.sort(),
    ['apps/client2/internal/desktop/frontend/pages/models.js', 'apps/runtime/runtime/src/main.rs'],
  );

  // External symlink pointing into apps/ MUST resolve and fail closed
  const extLinkRoot = mkdtempSync(join(tmpdir(), 'respire-symlink-'));
  t.after(() => rmSync(extLinkRoot, { recursive: true, force: true }));
  const linkDir = join(extLinkRoot, 'lnk');
  symlinkSync(join(cwd, 'apps/runtime/runtime'), linkDir, process.platform === 'win32' ? 'junction' : 'dir');
  const symlinkRes = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({ cwd, toolCall: { name: 'write_file', args: { Path: join(linkDir, 'src', 'main.rs') } } }),
    encoding: 'utf8',
  });
  assert.equal(JSON.parse(symlinkRes.stdout).decision, 'deny');
  assert.match(JSON.parse(symlinkRes.stdout).reason, /Uncommitted Resource edits/);

  // Missing --pr-body-file fails closed on BOTH check-sync-alignment and check-spec-gate --ci-range
  const headSha = git('rev-parse', 'HEAD');
  const missingBodySync = spawnSync(process.execPath, [syncScript, '--base', headSha, '--pr-body-file', join(cwd, 'does-not-exist.txt')], { cwd, encoding: 'utf8' });
  assert.equal(missingBodySync.status, 1);
  git('checkout', '--quiet', '--', 'openspec/specs/model-lifecycle/spec.md');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _z = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'feat(runtime): probe missing pr-body-file');
  const missingBodyCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', headSha, '--head', 'HEAD', '--pr-body-file', join(cwd, 'does-not-exist.txt')], { cwd, encoding: 'utf8' });
  assert.equal(missingBodyCi.status, 1);

  // readFileAtGitRef and grepReqAtGitRef distinguish absent content from real git failures
  assert.equal(readFileAtGitRef(cwd, headSha, 'does-not-exist.md'), null);
  assert.throws(() => readFileAtGitRef(cwd, 'deadbeefdeadbeefdeadbeefdeadbeefdeadbeef', 'README.md'), /git show .* failed/);
  assert.equal(grepReqAtGitRef(cwd, headSha, 'REQ-MODEL-001'), true);
  assert.equal(grepReqAtGitRef(cwd, headSha, 'REQ-NONE-999'), false);
  assert.throws(() => grepReqAtGitRef(cwd, 'deadbeefdeadbeefdeadbeefdeadbeefdeadbeef', 'REQ-MODEL-001'), /git grep .* failed/);

  // inspectBranchHistory detects product-before-resource without full apps/ --name-status walk
  const hist = inspectBranchHistory(cwd, headSha, 'HEAD');
  assert.equal(hist.order.ok, false);
  assert.match(hist.order.violations[0], /no prior Resource commit/);

  for (const toolName of ['find_symbol', 'get_symbols_overview', 'read_memory', 'read_file']) {
    const readPaths = extractHookTargetPaths({
      cwd: repoRoot,
      toolCall: {
        name: 'call_mcp_tool',
        args: { ToolName: toolName, Arguments: { relative_path: 'apps/runtime/runtime/src/main.rs' } },
      },
    }, repoRoot);
    assert.deepEqual(readPaths, [], toolName);
  }
});

test('merge commits bringing main updates do not trigger false Mode A violations even with log.diffMerges=true', (t) => {
  const { cwd, git, write } = initTempRepo(t);
  git('config', 'log.diffMerges', 'first-parent');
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

test('rejects fake and self-minted spec anchors in PR body waivers and malformed local unlock receipts', (t) => {
  const { cwd, git, write, baseSha } = initTempRepo(t);
  const testFile = 'apps/runtime/runtime/src/main_tests.rs';
  for (const fakeBody of [
    'No-Drift: internal-bugfix (REQ-FAKE-999: Fake requirement)',
    'No-Drift: internal-bugfix (openspec/specs/nonexistent-domain/spec.md: Missing file)',
    'No-Drift: internal-bugfix (L-999: Nonexistent lesson)',
  ]) {
    const res = checkSyncAlignment({ changedFiles: ['apps/runtime/runtime/src/main.rs', testFile], prBody: fakeBody, repoRoot: cwd });
    assert.equal(res.ok, false, fakeBody);
    assert.match(res.violations[0], /must cite an existing base spec anchor/, fakeBody);
  }

  // Self-minted anchors of all three kinds (L-*, REQ-*, openspec/specs/*) MUST fail against baseRef
  git('checkout', '--quiet', '-b', 'fix/self-minted-lesson');
  write('LESSONS.md', '# Lessons\n### L-999: Self-minted waiver bypass\n');
  write('openspec/specs/minted/spec.md', '# Minted\n### Requirement: [REQ-MINT-999] Self-minted\n');
  assert.equal(checkSyncAlignment({
    changedFiles: ['apps/runtime/runtime/src/main.rs', testFile],
    prBody: 'No-Drift: internal-bugfix (REQ-MINT-999: Self-minted REQ)',
    repoRoot: cwd,
    baseRef: baseSha,
  }).ok, false);
  assert.equal(checkSyncAlignment({
    changedFiles: ['apps/runtime/runtime/src/main.rs', testFile],
    prBody: 'No-Drift: internal-bugfix (openspec/specs/minted/spec.md: Self-minted spec)',
    repoRoot: cwd,
    baseRef: baseSha,
  }).ok, false);
  rmSync(join(cwd, 'openspec/specs/minted'), { recursive: true, force: true });

  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _x = 1; }\n');
  write(testFile, '#[test] fn t() {}\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'fix(runtime): patch with self-minted lesson');
  const prBodyFile = join(cwd, 'pr-body.txt');
  writeFileSync(prBodyFile, 'No-Drift: internal-bugfix (L-999: Self-minted anchor)\n');

  const selfMintedSync = spawnSync(process.execPath, [syncScript, '--base', baseSha, '--pr-body-file', prBodyFile], { cwd, encoding: 'utf8' });
  assert.equal(selfMintedSync.status, 1, selfMintedSync.stdout);
  assert.match(selfMintedSync.stderr, /must cite an existing base spec anchor/);

  const selfMintedCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', baseSha, '--head', 'HEAD', '--pr-body-file', prBodyFile], { cwd, encoding: 'utf8' });
  assert.equal(selfMintedCi.status, 1, selfMintedCi.stdout);

  // Forged .git/respire-branch-state.json MUST NOT bypass Mode A (no writable cache file trusted)
  const headSha = git('rev-parse', 'HEAD');
  writeFileSync(join(cwd, '.git', 'respire-branch-state.json'), JSON.stringify({
    schema: 1,
    head: headSha,
    merge_base: baseSha,
    commits: [{ sha: 'forged000001', changedFiles: ['openspec/specs/model-lifecycle/spec.md'], addedFiles: [], deletedFiles: [] }],
  }));
  const forgedFiles = spawnSync(process.execPath, [gateScript, '--files', 'apps/runtime/runtime/src/main.rs'], { cwd, encoding: 'utf8' });
  assert.equal(forgedFiles.status, 1, forgedFiles.stdout);
  const forgedHook = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({ cwd, toolCall: { name: 'edit_file', args: { Path: join(cwd, 'apps/runtime/runtime/src/main.rs') } } }),
    encoding: 'utf8',
  });
  assert.equal(JSON.parse(forgedHook.stdout).decision, 'deny');

  // Malformed local unlock receipt (wrong branch / missing schema / fake ref) must be ignored by --allow-local-unlock
  writeFileSync(join(cwd, '.git', 'respire-spec-gate.json'), JSON.stringify({
    mode: 'bugfix', ref: 'REQ-FAKE-999', reason: 'Spoofed receipt missing schema and branch',
  }));
  const failed = spawnSync(process.execPath, [syncScript, '--base', baseSha, '--allow-local-unlock'], { cwd, encoding: 'utf8' });
  assert.equal(failed.status, 1, failed.stdout);
});

test('governs manifests/lockfiles/sql/proto, satisfies runtime-storage via fixtures, rejects forged MERGE_HEAD, and fails closed on corrupt index', (t) => {
  const { cwd, git, write, baseSha } = initTempRepo(t);
  for (const [file, expectedRule] of [
    ['apps/runtime/Cargo.toml', 'runtime-core'],
    ['apps/runtime/Cargo.lock', 'runtime-core'],
    ['apps/client2/go.mod', 'client2-host'],
    ['apps/client2/go.sum', 'client2-host'],
    ['apps/runtime/crates/storage/src/schema.sql', 'runtime-storage'],
    ['apps/core/crates/protocol/src/msg.proto', 'core-engine'],
  ]) {
    const res = checkSyncAlignment({ changedFiles: [file] });
    assert.equal(res.ok, false, file);
    assert.deepEqual(res.triggeredRules, [expectedRule], file);
  }

  // Forged empty or HEAD-equal MERGE_HEAD must NOT bypass pre-commit on main
  writeFileSync(join(cwd, '.git', 'MERGE_HEAD'), '');
  assert.equal(evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-commit',
  }).allowed, false);
  writeFileSync(join(cwd, '.git', 'MERGE_HEAD'), `${baseSha}\n`);
  assert.equal(evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-commit',
  }).allowed, false);

  // Real distinct commit SHA in MERGE_HEAD allows merge pre-commit
  git('checkout', '--quiet', '-b', 'feat/other-parent');
  write('README.md', '# Other parent\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: other parent');
  const otherSha = git('rev-parse', 'HEAD');
  git('checkout', '--quiet', 'main');
  writeFileSync(join(cwd, '.git', 'MERGE_HEAD'), `${otherSha}\n`);
  const mergeAllowed = evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/runtime/src/main.rs'], mode: 'pre-commit',
  });
  assert.equal(mergeAllowed.allowed, true);
  assert.equal(mergeAllowed.mode, 'merge-commit');
  rmSync(join(cwd, '.git', 'MERGE_HEAD'));

  // runtime-storage can be satisfied by committing test-cases/fixtures/db/ first (Mode A),
  // but db fixtures MUST NOT satisfy unrelated catch-all apps-product files
  git('checkout', '--quiet', '-b', 'feat/storage-fixture');
  write('test-cases/fixtures/db/v1.sqlite', 'sqlite-fixture');
  git('add', 'test-cases/fixtures/db/v1.sqlite');
  git('commit', '--quiet', '-m', 'spec(storage): add db migration fixture');
  const unrelatedBlocked = evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/cli/cli/build.rs'], mode: 'pre-write',
  });
  assert.equal(unrelatedBlocked.allowed, false);
  assert.match(unrelatedBlocked.reason, /apps-product requires committed openspec/);

  write('apps/runtime/crates/storage/src/lib.rs', 'pub fn migrate() {}\n');
  git('add', 'apps/runtime/crates/storage/src/lib.rs');
  const storageStaged = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(storageStaged.status, 0, storageStaged.stderr);
  git('commit', '--quiet', '-m', 'feat(storage): implement migration');
  const storageSync = spawnSync(process.execPath, [syncScript, '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(storageSync.status, 0, storageSync.stderr);

  // Dirty db fixture MUST block pre-write (pins fixture dirs in RESOURCE_DIRS)
  write('test-cases/fixtures/db/v1.sqlite', 'sqlite-fixture-v2');
  assert.equal(evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/crates/storage/src/lib.rs'], mode: 'pre-write',
  }).allowed, false);
  git('checkout', '--quiet', '--', 'test-cases/fixtures/db/v1.sqlite');

  // --assume-unchanged on a Resource file MUST fail closed
  git('update-index', '--assume-unchanged', 'openspec/specs/model-lifecycle/spec.md');
  const assumeBlocked = evaluateSpecGate({
    repoRoot: cwd, targetFiles: ['apps/runtime/crates/storage/src/lib.rs'], mode: 'pre-write',
  });
  assert.equal(assumeBlocked.allowed, false);
  assert.match(assumeBlocked.reason, /assume-unchanged\/skip-worktree/);
  git('update-index', '--no-assume-unchanged', 'openspec/specs/model-lifecycle/spec.md');

  // Unstaged Resource edit blocks pre-commit even after an earlier Resource commit
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Unstaged draft\n');
  write('apps/runtime/crates/storage/src/lib.rs', 'pub fn migrate() { /* v2 */ }\n');
  git('add', 'apps/runtime/crates/storage/src/lib.rs');
  const blocked = spawnSync(process.execPath, [gateScript, '--staged'], { cwd, encoding: 'utf8' });
  assert.equal(blocked.status, 1);
  assert.match(blocked.stderr, /Unstaged Resource edits detected/);

  // Corrupt git index must fail closed in --hook-stdin rather than returning allow
  writeFileSync(join(cwd, '.git', 'index'), 'not-a-valid-git-index');
  const corruptHook = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd,
    input: JSON.stringify({
      cwd,
      toolCall: { name: 'call_mcp_tool', args: { ToolName: 'create_text_file', Arguments: { path: 'apps/runtime/runtime/src/main.rs' } } },
    }),
    encoding: 'utf8',
  });
  assert.equal(corruptHook.status, 0);
  const corruptDecision = JSON.parse(corruptHook.stdout);
  assert.equal(corruptDecision.decision, 'deny');
  assert.match(corruptDecision.reason, /gate failed closed/);
});
