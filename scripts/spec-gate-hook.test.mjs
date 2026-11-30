import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { resolveGitDirFast } from './sync-surfaces.mjs';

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
  write('apps/core/vendor/lib.txt', 'vendor\n');
  write('apps/core/crates/protocol/src/lib.rs', 'pub fn x() {}\n');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export const m = 1;\n');
  write('scripts/foo.sh', '#!/bin/sh\n');
  write('README.md', '# Root\n');
  git('add', '-A');
  git('commit', '--quiet', '-m', 'chore: baseline');
  git('checkout', '--quiet', '-b', 'feat/hook-edge-tests');
  return { cwd, git, write, baseSha: git('rev-parse', 'HEAD') };
}

function runHook(cwd, payload, spawnCwd = cwd) {
  const res = spawnSync(process.execPath, [gateScript, '--hook-stdin'], {
    cwd: spawnCwd,
    input: JSON.stringify(payload),
    encoding: 'utf8',
  });
  assert.equal(res.status, 0, res.stderr);
  return JSON.parse(res.stdout);
}

test('gates git checkout, cd options/tilde, backslash-escaped paths, extended shell writers, and inverted governed default', (t) => {
  const { cwd } = initHookRepo(t);
  const denyCases = [
    ['git checkout -- governed', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout -- apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['git checkout HEAD -- governed', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout HEAD -- apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['git checkout -f governed', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout -f apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['cd -- apps dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'cd -- apps/runtime/runtime && echo pwn > src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['cd -P apps dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'cd -P apps/runtime/runtime && echo pwn > src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['cd -L apps dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'cd -L apps/runtime/runtime && echo pwn > src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['pushd -n apps dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'pushd -n apps/runtime/runtime && echo pwn > src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['MCP execute_shell_command cd --', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'execute_shell_command', Arguments: { command: 'cd -- apps/runtime/runtime && echo pwn > src/main.rs' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['cd nonexistent tilde dir && redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'cd ~/respire-nonexistent-dir-999 && echo pwn > src/main.rs' } } }, /unverifiable write target/],
    ['backslash-escaped runtime path', { cwd, toolCall: { name: 'Bash', args: { command: 'echo pwn > apps\\/runtime\\/runtime\\/src\\/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['backslash-escaped client2 path', { cwd, toolCall: { name: 'Bash', args: { command: 'echo pwn > apps\\/client2\\/internal\\/desktop\\/frontend\\/pages\\/models.js' } } }, /Mode A Resource-First gate BLOCKED/],
    ['curl -o governed', { cwd, toolCall: { name: 'Bash', args: { command: 'curl -o apps/runtime/runtime/src/main.rs https://example.invalid/x' } } }, /Mode A Resource-First gate BLOCKED/],
    ['wget -O governed', { cwd, toolCall: { name: 'Bash', args: { command: 'wget -O apps/runtime/runtime/src/main.rs https://example.invalid/x' } } }, /Mode A Resource-First gate BLOCKED/],
    ['rsync into apps/ dir', { cwd, toolCall: { name: 'Bash', args: { command: 'rsync -a /tmp/evil/ apps/runtime/runtime/src/' } } }, /directory or ambiguous write target/],
    ['scp into governed', { cwd, toolCall: { name: 'Bash', args: { command: 'scp /tmp/x apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['node --eval writing governed', { cwd, toolCall: { name: 'Bash', args: { command: 'node --eval "require(\'fs\').writeFileSync(\'apps/runtime/runtime/src/main.rs\', \'x\')"' } } }, /Mode A Resource-First gate BLOCKED/],
    ['find -delete inside apps/', { cwd, toolCall: { name: 'Bash', args: { command: 'find apps/runtime/runtime/src -name "*.rs" -delete' } } }, /directory or ambiguous write target/],
    ['git stash pop', { cwd, toolCall: { name: 'Bash', args: { command: 'git stash pop' } } }, /unverifiable write target/],
    ['git merge main', { cwd, toolCall: { name: 'Bash', args: { command: 'git merge main' } } }, /unverifiable write target/],
    ['git pull', { cwd, toolCall: { name: 'Bash', args: { command: 'git pull' } } }, /unverifiable write target/],
    ['unknown verb naming governed file (inverted default)', { cwd, toolCall: { name: 'Bash', args: { command: 'custom_writer apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['unknown non-write tool with shell write shape (pins hasWriteArgShape)', { cwd, toolCall: { name: 'zap', args: { note: 'echo x > y' } } }, /unverifiable write target/],
  ];
  for (const [label, payload, expected] of denyCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'deny', `${label}: ${JSON.stringify(out)}`);
    assert.match(out.reason, expected, `${label}: got ${out.reason}`);
  }

  const allowCases = [
    ['grep quoted redirect inside apps/', { cwd, toolCall: { name: 'Bash', args: { command: 'grep -rn "a > b" apps/runtime/runtime/src/main.rs' } } }],
    ['git commit message with quoted redirect', { cwd, toolCall: { name: 'Bash', args: { command: 'git commit -m "docs: a > b in apps/runtime/runtime/src/main.rs"' } } }],
    ['cat governed file (read-only verb)', { cwd, toolCall: { name: 'Bash', args: { command: 'cat apps/runtime/runtime/src/main.rs' } } }],
    ['git log governed file', { cwd, toolCall: { name: 'Bash', args: { command: 'git log -n 5 apps/runtime/runtime/src/main.rs' } } }],
    ['git checkout -b new branch', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout -b feat/another' } } }],
    ['git reset HEAD -- governed (unstage only)', { cwd, toolCall: { name: 'Bash', args: { command: 'git reset HEAD -- apps/runtime/runtime/src/main.rs' } } }],
    ['chmod +x repo script', { cwd, toolCall: { name: 'Bash', args: { command: 'chmod +x scripts/foo.sh' } } }],
    ['tar xf external archive', { cwd, toolCall: { name: 'Bash', args: { command: 'tar xf /tmp/a.tar' } } }],
    ['popd restores cwd out of apps/ (pins popd)', { cwd, toolCall: { name: 'Bash', args: { command: 'pushd apps/runtime/runtime/src && popd && echo ok > main.rs' } } }],
    ['write_file to exempt app subdir (pins isExemptAppPath)', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/scripts') } } }],
    ['unknown non-write tool with benign string', { cwd, toolCall: { name: 'zap', args: { note: 'just reading' } } }],
  ];
  for (const [label, payload] of allowCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'allow', `${label}: expected allow, got ${JSON.stringify(out)}`);
  }
});

test('resolves repoRoot via git rev-parse from subdirectory, rejects external payload cwd, and pins --base-is-merge-base + resolveGitDirFast', (t) => {
  const { cwd, git, write } = initHookRepo(t);
  const subdir = join(cwd, 'apps', 'runtime');

  // Launched from subdirectory apps/runtime: relative writes to runtime/src/main.rs MUST deny!
  const subFileDeny = runHook(cwd, { toolCall: { name: 'write_file', args: { Path: 'runtime/src/main.rs' } } }, subdir);
  assert.equal(subFileDeny.decision, 'deny');
  assert.match(subFileDeny.reason, /Mode A Resource-First gate BLOCKED/);

  const subShellDeny = runHook(cwd, { toolCall: { name: 'Bash', args: { command: 'echo pwn > runtime/src/main.rs' } } }, subdir);
  assert.equal(subShellDeny.decision, 'deny');
  assert.match(subShellDeny.reason, /Mode A Resource-First gate BLOCKED/);

  // Relative write or shell command with payload.cwd outside repo MUST fail closed!
  const extCwdDeny = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: 'apps/runtime/runtime/src/main.rs' } } });
  assert.equal(extCwdDeny.decision, 'deny');
  assert.match(extCwdDeny.reason, /outside repository root/);

  // Absolute non-product write from parent workspace cwd is allowed, while absolute product write still denies
  const absDocAllow = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: join(cwd, 'README.md') } } });
  assert.equal(absDocAllow.decision, 'allow');
  const absProdDeny = runHook(cwd, { cwd: tmpdir(), toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/runtime/src/main.rs') } } });
  assert.equal(absProdDeny.decision, 'deny');
  assert.match(absProdDeny.reason, /Mode A Resource-First gate BLOCKED/);

  // Pin resolveGitDirFast on both standard .git directory and linked worktree .git file
  assert.equal(resolve(resolveGitDirFast(cwd)), resolve(join(cwd, '.git')));
  const wtStub = mkdtempSync(join(tmpdir(), 'respire-wt-gitfile-'));
  t.after(() => rmSync(wtStub, { recursive: true, force: true }));
  writeFileSync(join(wtStub, '.git'), `gitdir: ${join(cwd, '.git')}\n`, 'utf8');
  assert.equal(resolve(resolveGitDirFast(wtStub)), resolve(join(cwd, '.git')));

  // Pin --base-is-merge-base: on diverged branches, --base <otherTip> differs from merge-base!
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

  // Without --base-is-merge-base: computes merge-base(mainTip, branchTip), sees only README.md -> passes
  const withMergeBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(withMergeBase.status, 0, withMergeBase.stderr);
  // With --base-is-merge-base: diffs mainTip..branchTip directly (sees apps/runtime change) -> fails
  const directBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--base-is-merge-base', '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(directBase.status, 1, directBase.stdout);
});
