import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { checkDocs } from './check-docs.mjs';

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'respire-docs-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (rel, text = '') => {
    const file = join(root, rel);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text, 'utf8');
  };
  return { root, write };
}

test('checks every root document and nested documentation directory', t => {
  const { root, write } = fixture(t);
  for (const file of ['AGENTS.md', 'CLAUDE.md', 'README.md', 'CONTRIBUTING.md', 'LESSONS.md',
    'docs/nested/a.md', 'contracts/nested/a.md', 'prototypes/nested/a.md', 'test-cases/nested/a.md']) {
    write(file, '[missing](missing.md)');
  }
  const result = checkDocs(root);
  assert.equal(result.files, 9);
  assert.equal(result.errors.length, 9);
  assert.equal(result.ok, false);
});

test('accepts existing relative, root-relative, encoded and reference links', t => {
  const { root, write } = fixture(t);
  write('docs/a file.md');
  write('docs/subsystems/runtime.md', '[source](../../apps/runtime/main.rs#symbol)');
  write('apps/runtime/main.rs');
  write('README.md', [
    '[doc](docs/a%20file.md?mode=1#section)', '[root](/docs/a%20file.md)',
    '[angle](<docs/a file.md> "Title")', '[reference][doc]', '[doc]: docs/a%20file.md',
    '![image](docs/a%20file.md)', '[directory](docs/)',
  ].join('\n'));
  assert.deepEqual(checkDocs(root), { ok: true, errors: [], files: 3 });
});

test('ignores URLs, fragments, code spans and fenced examples', t => {
  const { root, write } = fixture(t);
  write('README.md', [
    '[web](https://example.invalid/missing)', '[email](mailto:test@example.invalid)',
    '[remote](//example.invalid/missing)', '[fragment](#section)', '`[example](missing.md)`',
    '```md', '[example](missing.md)', '```', '~~~md', '[example](missing.md)', '~~~',
  ].join('\n'));
  assert.equal(checkDocs(root).ok, true);
});

test('reports missing reference and image targets and invalid URL encoding', t => {
  const { root, write } = fixture(t);
  write('README.md', '[ref]: missing.md\n![image](missing.png)\n[bad](bad%ZZ.md)');
  assert.equal(checkDocs(root).errors.length, 3);
});

test('subsystem documents reject line anchors and stale code paths', t => {
  const { root, write } = fixture(t);
  write('apps/runtime/main.rs');
  write('docs/subsystems/runtime.md', '`apps/runtime/main.rs:L123`\n`apps/runtime/missing.rs`');
  const result = checkDocs(root);
  assert.equal(result.ok, false);
  assert.equal(result.errors.length, 2);
  assert.match(result.errors[0], /line-number anchors/);
  assert.match(result.errors[1], /Stale source path/);
});

test('subsystem documents accept concrete source paths and symbol links', t => {
  const { root, write } = fixture(t);
  write('apps/runtime/main.rs');
  write('docs/subsystems/runtime.md', '`apps/runtime/main.rs`\n[source](../../apps/runtime/main.rs#main)\nhttp://127.0.0.1:8787');
  write('docs/other.md', '`apps/runtime/missing.rs:L123`');
  assert.equal(checkDocs(root).ok, true);
});
