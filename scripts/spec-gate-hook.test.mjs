import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { collectBranchState, evaluateSpecGate } from './check-spec-gate.mjs';
import { checkCommitOrdering, checkSyncAlignment } from './check-sync-alignment.mjs';
import { extractHookTargetInfo, resolveRealPath } from './spec-gate-hook.mjs';
import { classifyProductFile, readFileAtGitRef, resolveGitDirFast, ruleSatisfiedBy, verifyAnySpecRefExists } from './sync-surfaces.mjs';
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
    ['MCP apply_patch backslash-escaped embedded path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: ' + (process.platform === 'win32' ? 'apps\\/runtime\\/runtime\\/src\\/main.rs' : 'apps/runtime/runtime/src/main.rs') + '\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['MCP apply_patch escaped client2 path', { cwd, toolCall: { name: 'call_mcp_tool', args: { ToolName: 'apply_patch', Arguments: { patch: '*** Update File: ' + (process.platform === 'win32' ? 'apps\\/client2\\/internal\\/desktop\\/frontend\\/pages\\/models.js' : 'apps/client2/internal/desktop/frontend/pages/models.js') + '\n' } } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch quoted unified diff header strips a/b after unquoting', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- "a/apps/runtime/runtime/src/main.rs"\n+++ "b/apps/runtime/runtime/src/main.rs"\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { 1; }\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch git rename-only patch', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'diff --git a/apps/runtime/runtime/src/main.rs b/apps/runtime/runtime/src/moved.rs\nsimilarity index 100%\nrename from apps/runtime/runtime/src/main.rs\nrename to apps/runtime/runtime/src/moved.rs\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch binary diff patch', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'Binary files a/apps/runtime/runtime/src/main.rs and b/apps/runtime/runtime/src/main.rs differ\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch multi-file unified diff without diff --git', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-# Root\n+# Updated\n--- a/apps/runtime/runtime/src/main.rs\n+++ b/apps/runtime/runtime/src/main.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { 1; }\n' } } }, /Mode A Resource-First gate BLOCKED/],
    ['apply_patch with no headers fails closed', { cwd, toolCall: { name: 'apply_patch', args: { patch: 'garbage with no file header' } } }, /unverifiable write target/],
    ['oversized distinct targets exceeding MAX_HOOK_TARGETS', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 600 }, (_, i) => `scripts/f${i}.mjs`) } } }, /unique target count exceeded limit \(512\)/],
    ['16385 duplicates exceed raw work budget', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 16385 }, () => 'README.md') } } }, /raw path item count exceeded work budget \(16384; 1 unique\)/],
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
    ['apply_patch updating README.md mentioning apps/ and ---/+++ body lines allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: README.md\n@@\n+see apps/core/crates/engine/src/lib.rs\n--- apps/core/crates/engine/src/lib.rs\n+++ apps/core/crates/engine/src/lib.rs\n' } } }],
    ['apply_patch updating governance spec enumerating apps/ allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: openspec/specs/governance/spec.md\n@@\n+covers apps/core, apps/runtime, apps/cli, apps/client2\n' } } }],
    ['apply_patch updating scripts/foo.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '*** Update File: scripts/foo.mjs\n+export const x = 1;\n' } } }],
    ['apply_patch unified diff on scripts/a.mjs allows', { cwd, toolCall: { name: 'apply_patch', args: { patch: '--- a/scripts/a.mjs\n+++ b/scripts/a.mjs\n@@ -1 +1 @@\n-x\n+y\n' } } }],
    ['5000 duplicate README.md paths dedupe before cap and allow', { cwd, toolCall: { name: 'write_file', args: { paths: Array.from({ length: 5000 }, () => 'README.md') } } }],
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
test('Wave 1: resolve symlinks before parent traversal, including payload cwd and dangling targets', (t) => {
  const { cwd, write } = initHookRepo(t);
  mkdirSync(join(cwd, 'd'));
  const linkType = process.platform === 'win32' ? 'junction' : 'dir';
  symlinkSync(join(cwd, 'apps/runtime'), join(cwd, 'd/l'), linkType);
  symlinkSync(
    process.platform === 'win32' ? join(cwd, 'apps/core/missing') : 'apps/core/missing',
    join(cwd, 'dangling-core'), linkType,
  );
  if (process.platform !== 'win32') {
    symlinkSync('../apps/core', join(cwd, 'd/a\\b'), 'dir');
    write('d/core/crates/engine/src/lib.rs', 'pub fn decoy() {}\n');
    symlinkSync('l/../core', join(cwd, 'd/nested'), 'dir');
    assert.equal(classifyProductFile('apps/core\\evil/x.rs')?.id, 'unregistered-app-surface');
  }
  for (const [label, payload] of [
    ['symlink then parent', { cwd, toolCall: { name: 'write_file', args: { Path: 'd/l/../core/crates/engine/src/lib.rs' } } }],
    ...(process.platform === 'win32' ? [
      ['backslash traversal', { cwd, toolCall: { name: 'write_file', args: { Path: 'd\\l\\..\\core\\crates\\engine\\src\\lib.rs' } } }],
    ] : [
      ['literal backslash in symlink name', { cwd, toolCall: { name: 'write_file', args: { Path: 'd/a\\b/crates/engine/src/lib.rs' } } }],
      ['nested symlink with existing lexical decoy', { cwd, toolCall: { name: 'write_file', args: { Path: 'd/nested/crates/engine/src/lib.rs' } } }],
    ]),
    ['shared cache after docs traversal', { cwd, toolCall: { name: 'write_file', args: { paths: ['d/l/../../README.md', 'd/l/../core/crates/engine/src/lib.rs'] } } }],
    ['relative payload cwd', { cwd: 'd/l/..', toolCall: { name: 'write_file', args: { Path: 'core/crates/engine/src/lib.rs' } } }],
    ['absolute payload cwd', { cwd: cwd + '/d/l/..', toolCall: { name: 'write_file', args: { Path: 'core/crates/engine/src/lib.rs' } } }],
    ['dangling symlink', { cwd, toolCall: { name: 'write_file', args: { Path: 'dangling-core/new.rs' } } }],
  ]) {
    const out = runHook(cwd, payload);
    assert.equal(out.decision, 'deny', label);
    assert.match(out.reason, /Mode A Resource-First gate BLOCKED/, label);
  }
  const doc = { cwd, toolCall: { name: 'write_file', args: { Path: 'd/l/../../README.md' } } };
  assert.equal(runHook(cwd, doc).decision, 'allow');
  assert.deepEqual(extractHookTargetInfo(doc, cwd).targets, ['README.md']);
  assert.equal(resolveRealPath('crates/engine/src/lib.rs', cwd + '/d/l/../core'), join(cwd, 'apps/core/crates/engine/src/lib.rs'));
});
test('Wave 1: path component budget applies before collapsing parent and dot segments', () => {
  const cwd = process.cwd();
  const inspect = (Path) => extractHookTargetInfo({ toolCall: { name: 'write_file', args: { Path } } }, cwd);
  assert.match(inspect('d/../'.repeat(129) + 'README.md').unverifiableReason, /path depth exceeded limit \(256\)/);
  assert.match(inspect('./'.repeat(256) + 'README.md').unverifiableReason, /path depth exceeded limit \(256\)/);
  assert.equal(resolveRealPath('./README.md', cwd), join(cwd, 'README.md'));
});
test('Wave 1: unique target cap and raw work budget are independent', () => {
  const inspect = (paths) => extractHookTargetInfo({ toolCall: { name: 'write_file', args: { paths } } }, process.cwd());
  for (const length of [5000, 16384]) {
    assert.equal(inspect(Array(length).fill('README.md')).unverifiableReason, null, String(length));
  }
  assert.match(inspect(Array(16385).fill('README.md')).unverifiableReason,
    /raw path item count exceeded work budget \(16384; 1 unique\)/);
  assert.equal(inspect(Array.from({ length: 512 }, (_, i) => 'scripts/f' + i + '.mjs')).unverifiableReason, null);
  assert.match(inspect(Array.from({ length: 600 }, (_, i) => 'scripts/f' + i + '.mjs')).unverifiableReason,
    /unique target count exceeded limit \(512\)/);
});
test('Wave 1: patch section boundaries cannot hide unverified or governed headers', (t) => {
  const { cwd } = initHookRepo(t);
  const core = 'apps/core/crates/engine/src/lib.rs';
  const docHeaders = '--- a/README.md\n+++ b/README.md\n';
  const docs = docHeaders + '@@ -1 +1 @@\n-old\n+new\n';
  const openDocs = '--- a/README.md\n+++ b/README.md\n@@\n+docs\n';
  const v4aDocs = '*** Begin Patch\n*** Update File: README.md\n@@\n+docs\n*** End Patch\n';
  const unifiedCore = '--- a/' + core + '\n+++ b/' + core + '\n@@ -1 +1 @@\n-x\n+y\n';
  const denyCases = [
    ['header-like hunk body before next hunk', docHeaders + '@@ -1 +1 @@\n--- a/' + core + '\n+++ b/' + core + '\n@@ -4 +4 @@\n-old\n+new\n', /Mode A Resource-First|unparseable patch/],
    ['decoy hunk before governed file headers', docs + '@@ -1 +1 @@\n--- a/' + core + '\n+++ b/' + core + '\n@@ -1 +1 @@\n-x\n+y\n', /Mode A Resource-First|unparseable patch/],
    ['v4a marker after unified hunk', docs + '*** Begin Patch\n' + unifiedCore, /unparseable patch/],
    ['v4a body stays body', '*** Update File: README.md\n@@\n' + unifiedCore, /unparseable patch/],
    ...['--- a/x\n+++ b/x\n', '--- /dev/null\n+++ b/x\n', '--- p0\n+++ p0\n@@ -1 +1 @@\n'].map(
      (headers) => ['unified headers inside v4a: ' + headers, '*** Update File: README.md\n@@\n' + headers, /unparseable patch/],
    ),
    ['v4a Begin Patch with unified core hunk', '*** Begin Patch\n*** Update File: README.md\n@@\n+docs\n' + unifiedCore, /unparseable patch/],
    ['v4a body with diff --git', '*** Begin Patch\n*** Update File: README.md\n@@\n+docs\ndiff --git a/' + core + ' b/' + core + '\n', /unparseable patch/],
    ['unified core hunk after End Patch', v4aDocs + unifiedCore, /unparseable patch/],
    ['c/w headers after completed hunk', docs + '--- c/' + core + '\n+++ w/' + core + '\n', /unparseable patch/],
    ['c/w headers after v4a section', v4aDocs + '--- c/' + core + '\n+++ w/' + core + '\n', /unparseable patch/],
    ['new counted file after uncounted hunk', openDocs + '--- a/' + core + '\n+++ b/' + core + '\n@@ -1 +1 @@\n-x\n+y\n', /Mode A Resource-First/],
    ['bare -p0 headers after docs', docs + '--- ' + core + '\n+++ ' + core + '\n', /unparseable patch/],
    ['rooted unified paths', '--- a//' + core + '\n+++ b//' + core + '\n', /unparseable patch/],
    ['rooted git diff paths', 'diff --git a//' + core + ' b//' + core + '\n', /unparseable patch/],
    ['nonstandard git prefixes', docs + 'diff --git c/' + core + ' w/' + core + '\n', /unparseable patch/],
    ['rename after uncounted docs hunk', openDocs + 'rename from ' + core + '\nrename to moved.rs\n', /Mode A Resource-First/],
    ['copy after docs hunk', openDocs + 'copy from ' + core + '\ncopy to copied.rs\n', /Mode A Resource-First/],
    ['binary a/b after docs hunk', openDocs + 'Binary files a/' + core + ' and b/' + core + ' differ\n', /Mode A Resource-First/],
    ['binary c/w after docs hunk', openDocs + 'Binary files c/' + core + ' and w/' + core + ' differ\n', /unparseable patch/],
    ['empty v4a path after docs', v4aDocs + '*** Update File: \n', /unparseable patch/],
    ['null v4a path after docs', v4aDocs + '*** Add File: /dev/null\n', /unparseable patch/],
    ['empty quoted v4a path', v4aDocs + '*** Delete File: ""\n', /unparseable patch/],
    ['null v4a move path', v4aDocs + '*** Move to: "/dev/null"\n', /unparseable patch/],
    ['end of file permits next v4a header', '*** Update File: README.md\n@@\n+docs\n*** End of File\n*** Update File: ' + core + '\n', /Mode A Resource-First/],
    ['empty rename path after docs', openDocs + 'rename from \n', /unparseable patch/],
    ['null copy path after docs', openDocs + 'copy to /dev/null\n', /unparseable patch/],
    ['both null unified paths', docs + '--- /dev/null\n+++ /dev/null\n', /unparseable patch/],
    ['both null binary paths', openDocs + 'Binary files /dev/null and /dev/null differ\n', /unparseable patch/],
    ['quoted timestamp on governed path', docs + '--- "a/' + core + '"\t2026-12-01\n+++ "b/' + core + '"\t2026-12-01\n', /Mode A Resource-First/],
    ['git header after uncounted hunk', openDocs + 'diff --git a/' + core + ' b/' + core + '\n', /Mode A Resource-First/],
    ['binary marker ends uncounted hunk', openDocs + 'GIT binary patch\n--- a/' + core + '\n+++ b/' + core + '\n', /Mode A Resource-First/],
    ['zero counts end hunk', '--- a/README.md\n+++ b/README.md\n@@ -0,0 +0,0 @@\n--- c/x\n+++ w/x\n', /unparseable patch/],
    ['added lines finish hunk', '--- /dev/null\n+++ b/README.md\n@@ -0,0 +1,2 @@\n+one\n+two\n--- c/x\n+++ w/x\n', /unparseable patch/],
    ['deleted lines finish hunk', '--- a/README.md\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-one\n-two\n--- c/x\n+++ w/x\n', /unparseable patch/],
    ...[
      ['incomplete at EOF', '@@ -1 +1 @@\n'],
      ['incomplete before next hunk', '@@ -1,2 +1,2 @@\n context\n@@ -4 +4 @@\n-old\n+new\n'],
      ['incomplete before next diff', '@@ -1 +1 @@\n-old\ndiff --git a/docs/x.md b/docs/x.md\n'],
      ['incomplete before next file headers', '@@ -1 +1 @@\n-old\n--- a/docs/x.md\n+++ b/docs/x.md\n@@ -1 +1 @@\n-old\n+new\n'],
      ['over-consumed old count', '@@ -1 +1 @@\n-old\n-extra\n+new\n'],
      ['over-consumed new count', '@@ -1 +1 @@\n+new\n+extra\n-old\n'],
      ['unexpected hunk line', '@@ -1 +1 @@\n-old\nunexpected\n+new\n'],
      ['malformed counted header', '@@ -1 +1 @\n-old\n+new\n'],
      ['extra line after zero counts', '@@ -0,0 +0,0 @@\n+extra\n'],
      ['extra context after completed hunk', '@@ -1 +1 @@\n-old\n+new\n extra\n'],
    ].map(([label, hunk]) => [label, docHeaders + hunk, /unparseable patch/]),
  ];
  for (const [label, patch, reason] of denyCases) {
    const out = runHook(cwd, { cwd, toolCall: { name: 'apply_patch', args: { patch } } });
    assert.equal(out.decision, 'deny', label + ': ' + JSON.stringify(out));
    assert.match(out.reason, reason, label);
  }
  const allowCases = [
    ['v4a solitary +++ b/example content', '*** Update File: README.md\n@@\n+++ b/example\n'],
    ['quoted timestamps', '--- "a/README.md"\t2026-12-01\n+++ "b/README.md"\t2026-12-01\n@@ -1 +1 @@\n-old\n+new\n'],
    ['single quoted timestamps', "--- 'a/README.md'\t2026-12-01\n+++ 'b/README.md'\t2026-12-01\n"],
    ['tabs inside quoted filenames', '--- "a/docs/a\tb.md"\t2026-12-01\n+++ "b/docs/a\tb.md"\t2026-12-01\n'],
    ['quoted git paths', 'diff --git "a/docs/a b.md" "b/docs/a b.md"\n'],
    ['counted unified body stays body', '--- a/README.md\n+++ b/README.md\n@@ -1,2 +1,2 @@\n--- a/' + core + '\n+++ b/' + core + '\n context\n'],
    ['omitted counts finish hunk', docs + '--- a/scripts/x.mjs\n+++ b/scripts/x.mjs\n'],
    ['blank context consumes both sides', '--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n\n--- a/scripts/x.mjs\n+++ b/scripts/x.mjs\n'],
    ['no-newline marker consumes neither side', '--- a/README.md\n+++ b/README.md\n@@ -1,2 +1,2 @@\n-old\n+new\n\\ No newline at end of file\n--- a/' + core + '\n+++ b/' + core + '\n'],
    ['null side of new file', '--- /dev/null\n+++ b/scripts/new.mjs\n@@ -0,0 +1 @@\n+x\n'],
  ];
  for (const [label, patch] of allowCases) {
    const out = runHook(cwd, { cwd, toolCall: { name: 'apply_patch', args: { patch } } });
    assert.equal(out.decision, 'allow', label + ': ' + JSON.stringify(out));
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
test('P3: unregistered app products fail closed across all gates and exemptions still allow', (t) => {
  const { cwd, git, write } = initHookRepo(t);
  const products = ['apps/neo/crates/engine/src/lib.rs', 'apps/NEW/x.rs', 'apps/evil.rs', 'apps/NEW/Cargo.toml'];
  const exempt = ['apps/neo/docs/README.md', 'apps/neo/scripts/build.sh', 'apps/neo/x_tests.rs', 'apps/README.md', 'apps/runtime/LICENSE'];
  const spec = 'openspec/specs/governance/spec.md';
  const regression = 'scripts/p3.test.mjs';
  const waiver = 'No-Drift: internal-bugfix (REQ-GOV-003: Fix existing product behavior)';
  for (const file of [...products, 'apps/neo/x.rs']) write(file, '// baseline\n');
  write(spec, '# Governance\n### Requirement: [REQ-GOV-003] Coverage\n');
  write(regression, '// baseline regression\n');
  git('add', ...products, 'apps/neo/x.rs', spec, regression);
  git('commit', '--quiet', '-m', 'test: seed unregistered product fixtures');
  git('branch', '-f', 'main', 'HEAD');
  const base = git('rev-parse', 'HEAD');
  const run = (...args) => spawnSync(process.execPath, [gateScript, ...args], { cwd, encoding: 'utf8' });
  git('rm', 'apps/neo/x.rs');
  assert.equal(run('--staged').status, 0);
  git('commit', '--quiet', '-m', 'test: remove unregistered product');
  assert.equal(run('--ci-range', '--base', base).status, 0);
  const sync = spawnSync(process.execPath, [syncScript, '--base', base], { cwd, encoding: 'utf8' });
  assert.equal(sync.status, 0, sync.stderr);
  for (const file of exempt) {
    write(file, '// exempt\n');
    assert.equal(classifyProductFile(file), null, file);
    assert.equal(runHook(cwd, { toolCall: { name: 'write_file', args: { Path: file } } }).decision, 'allow', file);
  }
  for (const description of ['document the planned apps/neo/src/lib.rs surface', 'apps/neo/src/lib.rs is planned']) {
    assert.equal(runHook(cwd, { toolCall: { name: 'edit_file', args: { Path: 'README.md', description } } }).decision, 'allow', description);
  }
  const custom = runHook(cwd, { toolCall: { name: 'edit_file', args: { CustomPath: 'apps/neo/x.rs' } } });
  assert.equal(custom.decision, 'deny');
  assert.match(custom.reason, /Unregistered/);
  const changedFiles = ['apps/core/crates/engine/src/lib.rs', regression];
  const mixed = { sha: 'u1', changedFiles: ['apps/neo/x.rs', ...changedFiles] };
  const { violations } = checkSyncAlignment({ changedFiles: mixed.changedFiles, commits: [mixed] });
  assert.match(violations.join('\n'), /unregistered-app-surface/);
  assert.match(violations.join('\n'), /Mode A violation/);
  const waived = checkSyncAlignment({ changedFiles, repoRoot: cwd, baseRef: base, prBody: waiver, commits: [mixed] });
  assert.deepEqual([waived.waived, waived.violations.length], [true, 0]);
  assert.throws(() => ruleSatisfiedBy(classifyProductFile('apps/neo/x.rs'), []), /Cannot evaluate satisfaction for unregistered surface rule/);
  assert.equal(checkSyncAlignment({ changedFiles: exempt, repoRoot: cwd }).ok, true);
  git('add', ...exempt);
  assert.equal(run('--staged').status, 0);
  git('commit', '--quiet', '-m', 'test: change only exempt app paths');
  assert.equal(run('--ci-range', '--base', base).status, 0);
  write(spec, '# Governance\n### Requirement: [REQ-GOV-003] Updated coverage\n');
  git('add', spec);
  git('commit', '--quiet', '-m', 'spec: commit governance Resource first');
  const resourceHead = git('rev-parse', 'HEAD');
  write('waiver.txt', waiver);
  for (const phase of ['resource', 'receipt']) {
    if (phase === 'receipt') {
      write('.git/respire-spec-gate.json', JSON.stringify({ schema: 1, mode: 'bugfix', branch: 'feat/hook-edge-tests', merge_base: base, ref: 'REQ-GOV-003', reason: 'Fix existing product behavior' }));
      assert.equal(collectBranchState(cwd, base).receipt?.ref, 'REQ-GOV-003');
      const cleanup = evaluateSpecGate({ repoRoot: cwd, targetFiles: ['apps/core/crates/engine/src/lib.rs'], stagedDeleted: ['apps/neo/x.rs'], mode: 'pre-commit' });
      assert.deepEqual([cleanup.allowed, cleanup.mode], [true, 'bugfix-unlock'], cleanup.reason);
    }
    for (const file of products) {
      assert.equal(classifyProductFile(file)?.id, 'unregistered-app-surface', file);
      const out = runHook(cwd, { toolCall: { name: 'write_file', args: { Path: file } } });
      assert.equal(out.decision, 'deny', phase + ': ' + file);
      assert.ok(out.reason.includes(file), out.reason);
      assert.match(out.reason, /SURFACE_RULES/);
      const merge = evaluateSpecGate({ repoRoot: cwd, targetFiles: [file], mode: 'pre-commit', branchState: { mergeInProgress: true } });
      assert.equal(merge.allowed, false, 'merge ' + file);
      for (const support of [{ changedFiles: [file, spec], declaredSurfaces: new Set(['*']) }, { changedFiles: [file, regression], prBody: waiver }]) {
        const alignment = checkSyncAlignment({ repoRoot: cwd, baseRef: base, ...support });
        assert.equal(alignment.ok, false, file);
        assert.equal(alignment.waived, false, file);
        assert.equal(alignment.violations.filter((v) => /unregistered/i.test(v)).length, 1, alignment.violations.join('; '));
      }
      write(file, '// changed ' + phase + '\n');
    }
    write(regression, '// regression ' + phase + '\n');
    git('add', ...products, regression);
    const staged = run('--staged');
    assert.equal(staged.status, 1, staged.stdout);
    assert.match(staged.stderr, /SURFACE_RULES/);
    for (const file of products) assert.ok(staged.stderr.includes(file), staged.stderr);
    git('commit', '--quiet', '-m', 'test: modify unregistered app products ' + phase);
    for (const args of [['--base', base], ['--base', resourceHead, '--pr-body-file', join(cwd, 'waiver.txt')]]) {
      const ci = run('--ci-range', ...args);
      assert.equal(ci.status, 1, ci.stdout);
      assert.equal(ci.stderr.split(/\r?\n/).filter((line) => /unregistered/i.test(line)).length, 1, ci.stderr);
    }
  }
});
test('P3: Git C-quoted patch paths are decoded before classification', (t) => {
  const { cwd } = initHookRepo(t);
  const docs = '--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-old\n+new\n';
  const cases = [
    ['docs-\\344\\270\\255\\346\\226\\207.md', null],
    ['\\141pps/neo/x.rs', /Unregistered/],
    ['apps/\\116EW/x.rs', /Unregistered/],
    ['apps/\\145vil.rs', /Unregistered/],
    ['\\141pps/core/crates/engine/src/lib.rs', /Mode A Resource-First/],
    ...['\\400bad.md', '\\x41bad.md', '\\377bad.md', '\\14'].map((file) => [file, /unparseable patch/]),
  ];
  for (const [escaped, reason] of cases) {
    const diff = 'diff --git "a/' + escaped + '" "b/' + escaped + '"\n';
    for (const header of [diff, '--- "a/' + escaped + '"\n+++ "b/' + escaped + '"\n', 'rename from "' + escaped + '"\n', 'copy to "' + escaped + '"\n', 'Binary files "a/' + escaped + '" and "b/' + escaped + '" differ\n', '*** Update File: "' + escaped + '"\n']) {
      const out = runHook(cwd, { toolCall: { name: 'apply_patch', args: { patch: header.startsWith('***') ? header + '@@\n+ok\n*** End Patch\n' : docs + header } } });
      assert.equal(out.decision, reason ? 'deny' : 'allow', header + JSON.stringify(out));
      if (reason) assert.match(out.reason, reason, header);
    }
  }
});
