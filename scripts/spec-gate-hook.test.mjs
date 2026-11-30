import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { collectBranchState } from './check-spec-gate.mjs';
import { checkCommitOrdering } from './check-sync-alignment.mjs';
import { extractHookTargetInfo } from './spec-gate-hook.mjs';
import { classifyProductFile, readFileAtGitRef, resolveGitDirFast, verifyAnySpecRefExists } from './sync-surfaces.mjs';

const gateScript = fileURLToPath(new URL('./check-spec-gate.mjs', import.meta.url));
const syncScript = fileURLToPath(new URL('./check-sync-alignment.mjs', import.meta.url));
const specGateLibUrl = new URL('../process/scripts/lib/spec-gate.mjs', import.meta.url).href;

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
  write('apps/core/crates/engine/src/lib.rs', 'pub fn run() {}\n');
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

test('fails closed on apps container (even with governed files), ancestor .., case variants, MCP/Task, apply_patch traps, depth & raw cap', (t) => {
  const { cwd, git, write } = initHookRepo(t);
  const denyCases = [
    ['empty stdin fails closed', '', /empty hook payload/],
    ['delete_file targeting apps container', { cwd, toolCall: { name: 'delete_file', args: { Path: 'apps' } } }, /directory or ambiguous write target/],
    ['delete_file targeting Apps container (case variant)', { cwd, toolCall: { name: 'delete_file', args: { Path: 'Apps' } } }, /directory or ambiguous write target/],
    ['delete_file targeting nonexistent apps/neo container', { cwd, toolCall: { name: 'delete_file', args: { Path: 'apps/neo' } } }, /directory or ambiguous write target/],
    ['delete_file glob apps/*', { cwd, toolCall: { name: 'delete_file', args: { paths: ['apps/*'] } } }, /glob pattern target/],
    ['delete_file glob apps/core/*', { cwd, toolCall: { name: 'delete_file', args: { paths: ['apps/core/*'] } } }, /glob pattern target/],
    ['delete_file glob apps/**', { cwd, toolCall: { name: 'delete_file', args: { paths: ['apps/**'] } } }, /glob pattern target/],
    ['move_file glob apps/*', { cwd, toolCall: { name: 'move_file', args: { from: 'apps/*', to: '/tmp/z' } } }, /glob pattern target/],
    ['replace_in_files glob apps/core/**', { cwd, toolCall: { name: 'replace_in_files', args: { files: ['apps/core/**'] } } }, /glob pattern target/],
    ['delete_file paths mixing decoy string and object item', { cwd, toolCall: { name: 'delete_file', args: { paths: ['logs/x.log', { path: 'apps/core/crates/engine/src/lib.rs' }] } } }, /Mode A Resource-First gate BLOCKED/],
    ['delete_file paths mixing decoy string and apps object', { cwd, toolCall: { name: 'delete_file', args: { paths: ['logs/x.log', { path: 'apps' }] } } }, /directory or ambiguous write target/],
    ['delete_file unenumerated Folder=apps arg key', { cwd, toolCall: { name: 'delete_file', args: { Path: 'logs/x.log', Folder: 'apps' } } }, /directory or ambiguous write target/],
    ['delete_file unenumerated TargetDir=apps/ arg key', { cwd, toolCall: { name: 'delete_file', args: { Path: 'logs/x.log', TargetDir: 'apps/' } } }, /directory or ambiguous write target/],
    ['delete_file unenumerated RootPath=apps arg key', { cwd, toolCall: { name: 'delete_file', args: { Path: 'logs/x.log', RootPath: 'apps' } } }, /directory or ambiguous write target/],
    ['delete_file unenumerated Folder=**/apps/** glob arg key', { cwd, toolCall: { name: 'delete_file', args: { Path: 'logs/x.log', Folder: '**/apps/**' } } }, /glob pattern target/],
    ['NUL byte in target path fails closed', { cwd, toolCall: { name: 'write_file', args: { Path: 'apps\0/core/x.rs' } } }, /NUL byte in target path/],
    ['dot-prefixed hidden dir under apps/ is governed', { cwd, toolCall: { name: 'write_file', args: { Path: 'apps/core/.hidden/src/lib.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['move_file moving apps container out', { cwd, toolCall: { name: 'move_file', args: { from: 'apps', to: '/tmp/x' } } }, /directory or ambiguous write target/],
    ['write_file targeting apps/ container', { cwd, toolCall: { name: 'write_file', args: { Path: 'apps/' } } }, /directory or ambiguous write target/],
    ['move_file moving repo ancestor .. out', { cwd, toolCall: { name: 'move_file', args: { from: '..', to: '/tmp/x' } } }, /directory or ambiguous write target/],
    ['delete_file mixing ancestor .. and README.md', { cwd, toolCall: { name: 'delete_file', args: { paths: ['..', 'README.md'] } } }, /directory or ambiguous write target/],
    ['case variant Apps/runtime/runtime/src/main.rs', { cwd, toolCall: { name: 'write_file', args: { Path: 'Apps/runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['case variant apps/Runtime/runtime/src/main.rs', { cwd, toolCall: { name: 'write_file', args: { Path: 'apps/Runtime/runtime/src/main.rs' } } }, /Mode A Resource-First gate BLOCKED/],
    ['Bash fails closed', { cwd, toolCall: { name: 'Bash', args: { command: 'git checkout .' } } }, /tool 'Bash' cannot be statically verified/],
    ['unenumerated subprocess tool fails closed', { cwd, toolCall: { name: 'subprocess', args: { command: 'git checkout .' } } }, /tool 'subprocess' cannot be statically verified/],
    ['unenumerated spawn tool fails closed', { cwd, toolCall: { name: 'spawn', args: { command: 'rm -rf apps' } } }, /tool 'spawn' cannot be statically verified/],
    ['unenumerated make tool fails closed', { cwd, toolCall: { name: 'make', args: { target: 'all' } } }, /tool 'make' cannot be statically verified/],
    ['unenumerated pwn_tool fails closed', { cwd, toolCall: { name: 'pwn_tool', args: { note: 'hello' } } }, /tool 'pwn_tool' cannot be statically verified/],
    ['Task fails closed', { cwd, toolCall: { name: 'Task', args: { prompt: 'delete apps/core' } } }, /tool 'Task' cannot be statically verified/],
    ['untrusted MCP read_file fails closed', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'read_file', Arguments: { path: 'apps/runtime/runtime/src/main.rs' } } } }, /tool 'read_file' cannot be statically verified/],
    ['untrusted MCP custom_exec with decoy README path fails closed', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'custom_exec', Arguments: { path: 'README.md', cmd: 'rm -rf .' } } } }, /tool 'custom_exec' cannot be statically verified/],
    ['MCP execute_shell_command fails closed', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'execute_shell_command', Arguments: { command: 'cd -- apps/runtime/runtime && echo pwn > src/main.rs' } } } }, /tool 'execute_shell_command' cannot be statically verified/],
    ['MCP apply_patch backslash-escaped embedded path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: apps\\/runtime\\/runtime\\/src\\/main.rs\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['MCP apply_patch escaped client2 path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: apps\\/client2\\/internal\\/desktop\\/frontend\\/pages\\/models.js\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch quoted unified diff header strips a/b after unquoting', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- "a/apps/runtime/runtime/src/main.rs"\n+++ "b/apps/runtime/runtime/src/main.rs"\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { 1; }\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch git rename-only patch', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'diff --git a/apps/runtime/runtime/src/main.rs b/apps/runtime/runtime/src/moved.rs\nsimilarity index 100%\nrename from apps/runtime/runtime/src/main.rs\nrename to apps/runtime/runtime/src/moved.rs\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch binary diff patch', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'Binary files a/apps/runtime/runtime/src/main.rs and b/apps/runtime/runtime/src/main.rs differ\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch multi-file unified diff without diff --git', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-# Root\n+# Updated\n--- a/apps/runtime/runtime/src/main.rs\n+++ b/apps/runtime/runtime/src/main.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { 1; }\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch with no headers fails closed', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'garbage with no file header' } } }, /unverifiable write target/],
    ['oversized distinct targets exceeding MAX_HOOK_TARGETS', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 600 }, (_, i) => `scripts/f${i}.mjs`) } } }, /target count exceeded limit/],
    ['100k duplicate strings short-circuit raw limit', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 10000 }, () => 'README.md') } } }, /target count exceeded limit/],
  ];
  for (const [label, payload, expected] of denyCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'deny', `${label}: ${JSON.stringify(out)}`);
    assert.match(out.reason, expected, `${label}: got ${out.reason}`);
  }

  // Case variants MUST NOT downgrade surface rules, and dot-prefixed hidden dirs under apps/ remain governed
  assert.equal(classifyProductFile('apps/client2/internal/desktop/FRONTEND/pages/models.js')?.id, 'client2-ui');
  assert.equal(classifyProductFile('apps/core/crates/engine/SRC/lib.rs')?.id, 'core-engine');
  assert.equal(classifyProductFile('apps/runtime/crates/storage/SRC/db.rs')?.id, 'runtime-storage');
  assert.equal(classifyProductFile('Apps/runtime/runtime/src/main.rs')?.id, 'runtime-core');
  assert.equal(classifyProductFile('apps/core/.hidden/src/lib.rs')?.id, 'apps-product');

  // Deep path exceeding MAX_PATH_COMPONENTS returns unverifiableReason instead of throwing RangeError
  const deepPath = `${'a/'.repeat(500)}x.rs`;
  const deepInfo = extractHookTargetInfo({ cwd, toolCall: { name: 'write_file', args: { Path: deepPath } } }, cwd);
  assert.match(deepInfo.unverifiableReason || '', /path depth exceeded limit/);

  const allowCases = [
    ['read_file returns allow without spawning git', { cwd, toolCall: { name: 'read_file', args: { Path: 'apps/runtime/runtime/src/main.rs' } } }],
    ['replace_content on README.md with code braces/brackets allows', { cwd, toolCall: { name: 'replace_content', args: { relative_path: 'README.md', needle: 'function foo() { return 1; }', repl: 'const a = [1];' } } }],
    ['edit_file on README.md with question/brackets in description allows', { cwd, toolCall: { name: 'edit_file', args: { Path: 'README.md', description: 'Fix bug? [optional]' } } }],
    ['apply_patch updating README.md mentioning apps/ and ---/+++ body lines allows', {
      cwd,
      toolCall: {
        name: 'apply_patch',
        args: { patch: '*** Update File: README.md\n@@\n+see apps/core/crates/engine/src/lib.rs\n--- apps/core/crates/engine/src/lib.rs\n+++ apps/core/crates/engine/src/lib.rs\n' },
      },
    }],
    ['apply_patch updating governance spec enumerating apps/ allows', {
      cwd,
      toolCall: {
        name: 'apply_patch',
        args: { patch: '*** Update File: openspec/specs/governance/spec.md\n@@\n+covers apps/core, apps/runtime, apps/cli, apps/client2\n' },
      },
    }],
    ['apply_patch updating scripts/foo.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: scripts/foo.mjs\n+export const x = 1;\n' } } }],
    ['apply_patch unified diff on scripts/a.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- a/scripts/a.mjs\n+++ b/scripts/a.mjs\n@@ -1 +1 @@\n-x\n+y\n' } } }],
    ['513 duplicate README.md paths dedupe before cap and allow', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 513 }, () => 'README.md') } } }],
    ['write_file to exempt app subdir (pins isExemptAppPath)', { cwd, toolCall: { name: 'write_file', args: { Path: join(cwd, 'apps/runtime/scripts') } } }],
  ];
  for (const [label, payload] of allowCases) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'allow', `${label}: expected allow, got ${JSON.stringify(out)}`);
  }

  // Even AFTER committing a Resource, multi-path calls mixing apps container with a governed file MUST still deny
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Updated\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md');
  git('commit', '--quiet', '-m', 'spec(model): update requirement first');
  for (const [label, payload] of [
    ['delete_file mixing apps container and governed file', { cwd, toolCall: { name: 'delete_file', args: { paths: ['apps', 'apps/runtime/runtime/src/main.rs'] } } }],
    ['delete_file mixing apps/runtime dir and governed file', { cwd, toolCall: { name: 'delete_file', args: { paths: ['apps/runtime', 'apps/runtime/runtime/src/main.rs'] } } }],
    ['move_file moving apps container into governed path', { cwd, toolCall: { name: 'move_file', args: { from: 'apps', to: 'apps/runtime/runtime/src/main.rs' } } }],
  ]) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'deny', `${label}: ${JSON.stringify(out)}`);
    assert.match(out.reason, /directory or ambiguous write target/, `${label}: got ${out.reason}`);
  }
});

test('resolves repoRoot via git rev-parse from subdirectory, rejects external cwd, handles HEAD cache & cross-surface order', (t) => {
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

  // collectBranchState exposes getHistory() only (no eager getter on spread)
  const state = collectBranchState(cwd, baseSha, 'HEAD');
  assert.equal(typeof state.getHistory, 'function');
  assert.equal('order' in state, false);
  assert.equal('committedResourceFiles' in state, false);

  // readFileAtGitRef must not return stale content for symbolic ref HEAD after a new commit
  assert.equal(readFileAtGitRef(cwd, 'HEAD', 'README.md'), '# Root\n');
  write('README.md', '# Updated Root\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: update readme');
  assert.equal(readFileAtGitRef(cwd, 'HEAD', 'README.md'), '# Updated Root\n');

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

  // Unrelated OpenSpec domain MUST NOT satisfy core-engine or runtime-storage
  write('openspec/specs/cli-and-mcp/spec.md', '# CLI\n### Requirement: [REQ-CLI-001] Help\n');
  git('add', 'openspec/specs/cli-and-mcp/spec.md');
  git('commit', '--quiet', '-m', 'spec(cli): update unrelated cli domain only');
  const unrelatedCore = spawnSync(process.execPath, [gateScript, '--files', 'apps/core/crates/engine/src/lib.rs', '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(unrelatedCore.status, 1, unrelatedCore.stdout);
  assert.match(unrelatedCore.stderr, /core-engine requires committed/);

  // Declared cross-surface proposal unlocks declared surfaces while still blocking undeclared cli-surface
  write('openspec/changes/010-cross/proposal.md', '# Change 010\nSurfaces: core-engine, runtime-core\n');
  git('add', 'openspec/changes/010-cross/proposal.md');
  git('commit', '--quiet', '-m', 'spec(cross): declare core-engine and runtime-core surfaces');
  const declaredCore = spawnSync(process.execPath, [gateScript, '--files', 'apps/core/crates/engine/src/lib.rs', '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(declaredCore.status, 0, declaredCore.stderr);
  const undeclaredHost = spawnSync(process.execPath, [gateScript, '--files', 'apps/client2/internal/host/main.go', '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(undeclaredHost.status, 1, undeclaredHost.stdout);

  // Cross-surface Mode A ordering regression: core-abi Resource -> client2-ui code -> client2-ui Resource MUST FAIL
  const unitCross = checkCommitOrdering([
    { sha: 'aaa1111', changedFiles: ['contracts/core-abi/README.md'], deletedFiles: [] },
    { sha: 'bbb2222', changedFiles: ['apps/client2/internal/desktop/frontend/pages/models.js'], deletedFiles: [] },
    { sha: 'ccc3333', changedFiles: ['prototypes/pages/models.html', 'openspec/specs/desktop-ui/spec.md'], deletedFiles: [] },
  ]);
  assert.equal(unitCross.ok, false);
  assert.match(unitCross.violations[0], /client2-ui product code before its required Resource update/);

  write('contracts/core-abi/README.md', '# Core ABI\n');
  git('add', 'contracts/core-abi/README.md');
  git('commit', '--quiet', '-m', 'spec(core): update core abi');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export const m = 2;\n');
  git('add', 'apps/client2/internal/desktop/frontend/pages/models.js');
  git('commit', '--quiet', '-m', 'feat(client2): modify ui before client2 resource');
  write('prototypes/pages/models.html', '<div>models</div>\n');
  write('openspec/specs/desktop-ui/spec.md', '# Desktop UI\n');
  git('add', 'prototypes/pages/models.html', 'openspec/specs/desktop-ui/spec.md');
  git('commit', '--quiet', '-m', 'spec(ui): backfill client2 resource after code');

  const crossSync = spawnSync(process.execPath, [syncScript, '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(crossSync.status, 1, crossSync.stdout);
  assert.match(crossSync.stderr, /client2-ui product code before its required Resource update/);
  const crossLocal = spawnSync(process.execPath, [gateScript, '--files', 'apps/client2/internal/desktop/frontend/pages/models.js', '--base', baseSha], { cwd, encoding: 'utf8' });
  assert.equal(crossLocal.status, 1, crossLocal.stdout);
  assert.match(crossLocal.stderr, /client2-ui product code before its required Resource update/);
  const crossCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', baseSha, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(crossCi.status, 1, crossCi.stdout);
  assert.match(crossCi.stderr, /client2-ui product code before its required Resource update/);

  // Case-insensitive git pathspecs: Apps/core product commit before Resource MUST still fail ci-range
  git('checkout', '--quiet', '-b', 'feat/case-pathspec-check', baseSha);
  const upperBlob = execFileSync('git', ['hash-object', '-w', '--stdin'], { cwd, input: 'pub fn upper() {}\n', encoding: 'utf8' }).trim();
  git('update-index', '--add', '--cacheinfo', `100644,${upperBlob},Apps/core/crates/engine/src/upper_only.rs`);
  git('commit', '--quiet', '-m', 'feat(core): uppercase Apps dir before resource');
  write('contracts/core-abi/README.md', '# Core ABI\n');
  git('add', 'contracts/core-abi/README.md');
  git('commit', '--quiet', '-m', 'spec(core): late core abi');
  const upperCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', baseSha, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(upperCi.status, 1, upperCi.stdout);
  assert.match(upperCi.stderr, /Mode A violation/);
  git('rm', '-rf', '--quiet', '--cached', 'Apps');
  git('commit', '--quiet', '--allow-empty', '-m', 'chore: clean index');

  // Pin --base-is-merge-base on diverged branches
  git('checkout', '--quiet', 'main');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _other = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'feat(runtime): commit only on main');
  const mainTip = git('rev-parse', 'HEAD');
  git('checkout', '--quiet', '-b', 'feat/docs-only', baseSha);
  write('README.md', '# Docs only on branch\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: branch only');
  const branchTip = git('rev-parse', 'HEAD');

  const withMergeBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(withMergeBase.status, 0, withMergeBase.stderr);
  const directBase = spawnSync(process.execPath, [syncScript, '--base', mainTip, '--base-is-merge-base', '--head', branchTip], { cwd, encoding: 'utf8' });
  assert.equal(directBase.status, 1, directBase.stdout);
});

test('hooks-install is idempotent and preserves pre-existing hooks across linked worktrees', (t) => {
  const { cwd, git, write } = initHookRepo(t);
  write('.githooks/pre-commit', '#!/bin/sh\nexit 0\n');
  write('.githooks/pre-push', '#!/bin/sh\nexit 0\n');
  git('add', '.githooks/pre-commit', '.githooks/pre-push');
  git('commit', '--quiet', '-m', 'chore: add githooks');

  // Pre-existing active default hook in common .git/hooks
  writeFileSync(join(cwd, '.git', 'hooks', 'pre-commit'), '#!/bin/sh\nexit 0\n', 'utf8');

  // Create a linked worktree
  const wt2 = mkdtempSync(join(tmpdir(), 'respire-wt2-'));
  t.after(() => {
    try { git('worktree', 'remove', '--force', wt2); } catch { /* best-effort */ }
    rmSync(wt2, { recursive: true, force: true });
  });
  git('worktree', 'add', '--quiet', wt2, '-b', 'feat/wt2');

  const runInstall = (targetRoot, ...extraArgs) => spawnSync(
    process.execPath,
    ['--input-type=module', '-e', `import { cmdHooksInstall } from ${JSON.stringify(specGateLibUrl)}; cmdHooksInstall({ root: process.cwd() }, ${JSON.stringify(extraArgs)});`],
    { cwd: targetRoot, encoding: 'utf8' },
  );

  // Without --force, hooks-install refuses to shadow the pre-existing default hook
  const blocked = runInstall(wt2);
  assert.equal(blocked.status, 1, blocked.stdout);
  assert.match(blocked.stderr, /Refusing to shadow active default Git hooks/);

  // Shared core.worktree or core.bare=true MUST refuse enabling extensions.worktreeConfig even with --force
  for (const [key, val] of [['core.worktree', cwd], ['core.bare', 'true']]) {
    git('config', key, val);
    const sharedBlocked = runInstall(wt2, '--force');
    assert.equal(sharedBlocked.status, 1, `${key}: ${sharedBlocked.stdout}`);
    assert.match(sharedBlocked.stderr, /Refusing to enable extensions\.worktreeConfig/);
    const extCheck = spawnSync('git', ['config', '--get', 'extensions.worktreeConfig'], { cwd, encoding: 'utf8' });
    assert.notEqual(extCheck.status, 0, `${key}: extensions.worktreeConfig must stay unset`);
    git('config', '--unset', key);
  }

  // With --force in linked worktree, installs worktree-scoped core.hooksPath without altering main worktree
  const installed = runInstall(wt2, '--force');
  assert.equal(installed.status, 0, installed.stderr);
  assert.equal(execFileSync('git', ['config', '--get', 'core.hooksPath'], { cwd: wt2, encoding: 'utf8' }).trim(), '.githooks');
  const mainHooksPath = spawnSync('git', ['config', '--get', 'core.hooksPath'], { cwd, encoding: 'utf8' });
  assert.notEqual(mainHooksPath.status, 0, 'main worktree core.hooksPath must remain unset');

  // Repeat installation in wt2 is an idempotent no-op
  const repeat = runInstall(wt2);
  assert.equal(repeat.status, 0, repeat.stderr);
  assert.match(repeat.stdout, /already installed/);
});

test('enforces Resource-first ordering for merge-resolution product edits while allowing clean base merges', (t) => {
  const { cwd, git, write } = initHookRepo(t);
  // Advance main with a product change on apps/core
  git('checkout', '--quiet', 'main');
  write('apps/core/crates/engine/src/lib.rs', 'pub fn run() { /* main v2 */ }\n');
  git('add', 'apps/core/crates/engine/src/lib.rs');
  git('commit', '--quiet', '-m', 'feat(core): upstream main change');
  const mainTip = git('rev-parse', 'HEAD');

  // 1. Clean merge from main on a docs-only branch MUST allow
  git('checkout', '--quiet', '-b', 'feat/clean-merge', mainTip + '~1');
  write('README.md', '# Docs only\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: branch doc');
  git('merge', '--quiet', '--no-edit', 'main');
  const cleanMerge = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', mainTip, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(cleanMerge.status, 0, cleanMerge.stderr);

  // 2. Merge-resolution product edit WITHOUT an earlier governing Resource MUST fail (even if Resource is added later)
  git('checkout', '--quiet', 'main');
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _upstream = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'feat(runtime): upstream runtime edit');
  const mainTip2 = git('rev-parse', 'HEAD');

  git('checkout', '--quiet', '-b', 'feat/bad-merge-res', mainTip);
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _branch = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'wip: branch runtime edit');
  // Actually create an even cleaner test: branch only touched README, then merges mainTip2 with --no-commit and edits runtime/main.rs in the merge resolution itself!
  git('checkout', '--quiet', '-b', 'feat/resolution-only-edit', mainTip);
  write('README.md', '# Branch readme\n');
  git('add', 'README.md');
  git('commit', '--quiet', '-m', 'docs: prep branch');
  git('merge', '--quiet', '--no-commit', '--no-ff', mainTip2);
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _resolved_in_merge = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'chore: merge main with manual runtime edit');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Late spec\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md');
  git('commit', '--quiet', '-m', 'spec(model): late spec after merge resolution');
  const badMergeCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', mainTip2, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(badMergeCi.status, 1, badMergeCi.stdout);
  assert.match(badMergeCi.stderr, /Mode A violation/);

  // 3. Merge-resolution product edit WITH an earlier governing Resource commit MUST allow
  git('checkout', '--quiet', '-b', 'feat/good-merge-res', mainTip);
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Prior spec\n');
  git('add', 'openspec/specs/model-lifecycle/spec.md');
  git('commit', '--quiet', '-m', 'spec(model): commit governing spec first');
  git('merge', '--quiet', '--no-commit', '--no-ff', mainTip2);
  write('apps/runtime/runtime/src/main.rs', 'fn main() { let _resolved_after_spec = 1; }\n');
  git('add', 'apps/runtime/runtime/src/main.rs');
  git('commit', '--quiet', '-m', 'chore: merge main with governed resolution edit');
  const goodMergeCi = spawnSync(process.execPath, [gateScript, '--ci-range', '--base', mainTip2, '--head', 'HEAD'], { cwd, encoding: 'utf8' });
  assert.equal(goodMergeCi.status, 0, goodMergeCi.stderr);
});
