import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { resolveGitDirFast, verifyAnySpecRefExists } from './sync-surfaces.mjs';

const gateScript = fileURLToPath(new URL('./check-spec-gate.mjs', import.meta.url));
const syncScript = fileURLToPath(new URL('./check-sync-alignment.mjs', import.meta.url));

function initHookRepo(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'respire-hook-edge-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
  const write = (rel, content) => {
    const full = join(cwd, rel);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content, 'utf8');
  };
  git('init', '--quiet', '-b', 'main', '--object-format=sha1');
  git('config', 'user.name', 'Hook Edge Test');
  git('config', 'user.email', 'hook-edge@example.invalid');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Catalog\n');
  write('apps/runtime/runtime/src/main.rs', 'fn main() {}\n');
  write('apps/runtime/scripts/build.sh', '#!/bin/sh\necho ok\n');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export const m = 1;\n');
  write('README.md', '# Root\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'chore: baseline');
  git('checkout', '--quiet', '-b', 'feat/hook-edge-tests');
  return { cwd, git, write, baseSha: git('rev-parse', 'HEAD') };
}

function runHook(cwd, payload, spawnCwd = cwd) {
  const res = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd: spawnCwd,
    input: typeof payload === 'string' ? payload : JSON.stringify(payload),
    encoding: 'utf8',
  });
  assert.equal(res.status, 0, res.stderr);
  return JSON.parse(res.stdout);
}

test('fails closed on apps container, unenumerated/shell tools, empty stdin, and deduped target cap; allows non-governed apply_patch', (t) => {
  const { cwd } = initHookRepo(t);
  const denyCases = [
    ['empty stdin fails closed', '', /empty hook payload/],
    ['delete_file targeting apps container', { cwd, toolCall: { name: 'delete_file', args: { Path: 'apps' } } }, /directory or ambiguous write target/],
    ['move_file moving apps container out', { cwd, toolCall: { name: 'move_file', args: { from: 'apps', to: '/tmp/x' } } }, /directory or ambiguous write target/],
    ['write_file targeting apps/ container', { cwd, toolCall: { name: 'write_file', args: { Path: 'apps/' } } }, /directory or ambiguous write target/],
    ['Bash fails closed', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout .' } } }, /tool 'Bash' cannot be statically verified/],
    ['unenumerated subprocess tool fails closed', { cwd, toolCall: { name: 'subprocess', args: { command: 'git checkout .' } } }, /tool 'subprocess' cannot be statically verified/],
    ['unenumerated spawn tool fails closed', { cwd, toolCall: { name: 'spawn', args: { command: 'rm -rf apps' } } }, /tool 'spawn' cannot be statically verified/],
    ['unenumerated make tool fails closed', { cwd, toolCall: { name: 'make', args: { target: 'all' } } }, /tool 'make' cannot be statically verified/],
    ['unenumerated pwn_tool fails closed', { cwd, toolCall: { name: 'pwn_tool', args: { note: 'hello' } } }, /tool 'pwn_tool' cannot be statically verified/],
    ['MCP execute_shell_command fails closed', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'execute_shell_command', Arguments: { command: 'cd -- apps/runtime/runtime && echo pwn > src/main.rs' } } } }, /tool 'execute_shell_command' cannot be statically verified/],
    ['MCP apply_patch backslash-escaped embedded path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: apps\\/runtime\\/runtime\\/src\\/main.rs\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['MCP apply_patch escaped client2 path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: apps\\/client2\\/internal\\/desktop\\/frontend\\/pages\\/models.js\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch with no headers fails closed', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'garbage with no file header' } } }, /unverifiable write target/],
    ['oversized distinct targets exceeding MAX_HOOK_TARGETS', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 600 }, (_, i) => `scripts/f${i}.mjs`) } } }, /target count exceeded limit/],
  ];
  for (const [label, payload, expected] of denyCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'deny', `${label}: ${JSON.stringify(out)}`);
    assert.match(out.reason, expected, `${label}: got ${out.reason}`);
  }

  const allowCases = [
    ['read_file returns allow without spawning git', { cwd, toolCall: { name: 'read_file', args: { Path: 'apps/runtime/runtime/src/main.rs' } } }],
    ['apply_patch updating README.md allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: README.md\n+hello\n' } } }],
    ['apply_patch updating scripts/foo.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: scripts/foo.mjs\n+export const x = 1;\n' } } }],
    ['apply_patch unified diff on scripts/a.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- a/scripts/a.mjs\n+++ b/scripts/a.mjs\n@@ -1 +1 @@\n-x\n+y\n' } } }],
    ['513 duplicate README.md paths dedupe before cap and allow', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 513 }, () => 'README.md') } } }],
    ['write_file to exempt app subdir (pins isExemptAppPath)', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/scripts') } } }],
  ];
  for (const [label, payload] of allowCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'allow', `${label}: expected allow, got ${JSON.stringify(out)}`);
  }
});

test('resolves repoRoot via git rev-parse from subdirectory, rejects external payload cwd, batches spec refs, and pins --base-is-merge-base + resolveGitDirFast', (t) => {
  const { cwd, git, write, baseSha } = initHookRepo(t);
  const subdir = join(cwd, 'apps', 'runtime');

  const subFileDeny = runHook(cwd, { toolCall: { name: 'write_file', args: { Path: 'runtime/src/main.rs' } } }, subdir);
  assert.equal(subFileDeny.decision, 'deny');
  assert.match(subFileDeny.reason, /Mode A Resource-First gate BLOCKED/);

  const extCwdDeny = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: 'apps/runtime/runtime/src/main.rs' } } });
  assert.equal(extCwdDeny.decision, 'deny');
  assert.match(extCwdDeny.reason, /outside repository root/);

  const absDocAllow = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: join(cwd, 'README.md') } } });
  assert.equal(absDocAllow.decision, 'allow');
  const absProdDeny = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/runtime/src/main.rs') } } });
  assert.equal(absProdDeny.decision, 'deny');
  assert.match(absProdDeny.reason, /Mode A Resource-First gate BLOCKED/);

  // Batched verifyAnySpecRefExists checks multiple spec paths and REQ IDs in one batch
  assert.equal(verifyAnySpecRefExists(cwd, ['openspec/specs/nope-1/spec.md', 'openspec/specs/model-lifecycle/spec.md'], { gitRef: baseSha }), true);
  assert.equal(verifyAnySpecRefExists(cwd, ['openspec/specs/nope-1/spec.md', 'openspec/specs/nope-2/spec.md'], { gitRef: baseSha }), false);
  assert.equal(verifyAnySpecRefExists(cwd, ['REQ-NONE-001', 'REQ-MODEL-001'], { gitRef: baseSha }), true);
  assert.throws(() => verifyAnySpecRefExists(cwd, ['openspec/specs/model-lifecycle/spec.md'], { gitRef: 'deadbeefdeadbeefdeadbeefdeadbeefdeadbeef' }), /git cat-file .* failed/);

  // Pin resolveGitDirFast on both standard .git directory and linked worktree .git file
  assert.equal(resolve(resolveGitDirFast(cwd)), resolve(join(cwd, '.git')));
  const wtStub = mkdtempSync(join(tmpdir(), 'respire-wt-gitfile-'));
  t.after(() => rmSync(wtStub, { recursive: true, force: true }));
  writeFileSync(join(wtStub, '.git'), `gitdir: ${join(cwd, '.git')}\n`, 'utf8');
  assert.equal(resolve(resolveGitDirFast(wtStub)), resolve(join(cwd, '.git')));

  // Pin --base-is-merge-base on diverged branches
  git('checkout', '--quiet', 'main');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _other = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'feat(runtime): commit only on main');
  const mainTip = git('rev-parse', 'HEAD');
  git('checkout', '--quiet', 'feat/hook-edge-tests');
  write('README.md', '# Docs only on branch\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: branch only');
  const branchTip = git('rev-parse', 'HEAD');

  const withMergeBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(withMergeBase.status, 0, withMergeBase.stderr);
  const directBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--base-is-merge-base', '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(directBase.status, 1, directBase.stdout);
});
