import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkSyncAlignment } from './check-sync-alignment.mjs';
import { extractVisibleWaiverBody, extractVisibleWaiverLines, extractWaiverReason } from './sync-alignment-markdown.mjs';
import { normalizePathForPlatform } from './sync-surfaces.mjs';

const route = 'apps/runtime/crates/commands/src/runtime_http/v1/memories.rs';
const routeTest = 'apps/runtime/crates/commands/src/runtime_http/v1/memories_tests.rs';
const catalog = 'apps/client2/internal/host/models_catalog.go';
const page = 'apps/client2/internal/desktop/frontend/pages/memories.mjs';
const cli = 'apps/cli/cli/src/main.rs';
const waiver = 'No-Drift: internal-bugfix (REQ-MODEL-001: Fix stale state)';
const noTriggers = { ok: true, triggeredRules: [], violations: [], waived: false };

test('ignores docs-only and unrelated changes', () => {
  assert.deepEqual(checkSyncAlignment({ changedFiles: ['', 'README.md', 'apps/core/docs/notes.md', 'apps/runtime/scripts/build.sh'] }), noTriggers);
});

test('CLI ignores changes unique to the base branch', (context) => {
  const cwd = mkdtempSync(join(tmpdir(), 'check-sync-alignment-'));
  context.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
  git('init', '--quiet', '--object-format=sha1');
  git('config', 'user.name', 'Sync Alignment Test');
  git('config', 'user.email', 'sync-alignment@example.invalid');
  git('commit', '--quiet', '--allow-empty', '-m', 'Common ancestor');
  const ancestor = git('rev-parse', 'HEAD');

  mkdirSync(join(cwd, dirname(route)), { recursive: true });
  writeFileSync(join(cwd, route), '');
  git('add', '--', route);
  git('commit', '--quiet', '-m', 'Change Runtime route on base');
  const base = git('rev-parse', 'HEAD');

  git('checkout', '--quiet', '--detach', ancestor);
  writeFileSync(join(cwd, 'README.md'), '');
  git('add', '--', 'README.md');
  git('commit', '--quiet', '-m', 'Change documentation on head');
  const head = git('rev-parse', 'HEAD');

  const script = fileURLToPath(new URL('./check-sync-alignment.mjs', import.meta.url));
  const output = execFileSync(process.execPath, [script, '--base', base, '--head', head], { cwd, encoding: 'utf8' });
  assert.match(output, /no governed surfaces changed/);
});

test('CLI rejects a waiver when the regression test was deleted', (context) => {
  const cwd = mkdtempSync(join(tmpdir(), 'check-sync-alignment-'));
  context.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
  git('init', '--quiet', '--object-format=sha1');
  git('config', 'user.name', 'Sync Alignment Test');
  git('config', 'user.email', 'sync-alignment@example.invalid');
  mkdirSync(join(cwd, dirname(route)), { recursive: true });
  writeFileSync(join(cwd, route), 'original route');
  writeFileSync(join(cwd, routeTest), 'regression test');
  git('add', '--', route, routeTest);
  git('commit', '--quiet', '-m', 'Add route and regression test');
  const base = git('rev-parse', 'HEAD');

  writeFileSync(join(cwd, route), 'updated route');
  git('rm', '--quiet', '--', routeTest);
  git('commit', '--quiet', '-am', 'Update route and delete regression test');
  const prBodyFile = join(cwd, 'pr-body.txt');
  writeFileSync(prBodyFile, waiver);

  const script = fileURLToPath(new URL('./check-sync-alignment.mjs', import.meta.url));
  const result = spawnSync(process.execPath, [script, '--base', base, '--pr-body-file', prBodyFile], { cwd, encoding: 'utf8' });
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /fail-first regression test/);
});

const surfaces = [
  ['runtime-http', [route], ['contracts/runtime-api/openapi.yaml']],
  ['model-catalog', [
    catalog,
    'apps/runtime/crates/app/src/embedding/catalog.rs',
    'apps/runtime/crates/core-sdk/src/model_probe/probe.rs',
    'apps/runtime/runtime/src/model_control/slots.rs',
  ], ['openspec/specs/model-lifecycle/spec.md']],
  ['runtime-core', [
    'apps/runtime/runtime/src/main.rs',
    'apps/runtime/crates/app/src/diary.rs',
    'apps/runtime/spawn/src/owner_credential/mod.rs',
  ], ['openspec/specs/architecture-guardrails/spec.md']],
  ['client2-ui', [
    'apps/client2/internal/desktop/frontend/app.js',
    ...['pages', 'onboarding', 'memory', 'styles', 'ui'].map((directory) =>
      `apps/client2/internal/desktop/frontend/${directory}/index.mjs`
    ),
  ], ['prototypes/pages/models.html', 'openspec/specs/desktop-ui/spec.md']],
  ['cli-surface', [
    cli,
    'apps/cli/cli/src/mcp/server.rs',
    'apps/cli/cli/src/doctor/mod.rs',
    'apps/cli/crates/commands/src/rpc/client.rs',
  ], ['openspec/specs/cli-and-mcp/spec.md']],
];

for (const [rule, sources, supporting] of surfaces) {
  test(`${rule} requires a corresponding governance change`, () => {
    for (const source of sources) {
      const failed = checkSyncAlignment({ changedFiles: [source, 'openspec/ROADMAP.md', 'test-cases/README.md', 'test-cases/scenarios/001-health-and-capabilities.yaml'] });
      assert.equal(failed.ok, false);
      assert.deepEqual(failed.triggeredRules, [rule]);
      assert.equal(failed.waived, false);
      assert.equal(failed.violations.length, 1);
      assert.match(failed.violations[0], new RegExp(rule));

      assert.deepEqual(checkSyncAlignment({ changedFiles: [source, ...supporting] }), {
        ok: true, triggeredRules: [rule], violations: [], waived: false,
      });
    }
  });
}

test('checks each triggered rule against its own allowed directories and normalizes Windows paths', () => {
  const changedFiles = ['./' + route, page, './contracts/runtime-api/openapi.yaml'];
  const result = checkSyncAlignment({ changedFiles });
  assert.equal(result.ok, false);
  assert.deepEqual(result.triggeredRules, ['runtime-http', 'client2-ui']);
  assert.equal(result.violations.length, 1);
  assert.match(result.violations[0], /^client2-ui/);
  assert.equal(normalizePathForPlatform('contracts\\runtime-api\\openapi.yaml', true), 'contracts/runtime-api/openapi.yaml');
  assert.equal(normalizePathForPlatform('contracts\\runtime-api\\openapi.yaml', false), 'contracts\\runtime-api\\openapi.yaml');
  if (process.platform === 'win32') {
    const windows = checkSyncAlignment({ changedFiles: [route.replaceAll('/', '\\'), page, 'contracts\\runtime-api\\openapi.yaml'] });
    assert.deepEqual(windows.triggeredRules, ['runtime-http', 'client2-ui']);
    assert.equal(windows.violations.length, 1);
  } else {
    const posix = checkSyncAlignment({ changedFiles: ['apps/core\\docs/x.rs'] });
    assert.equal(posix.ok, false);
    assert.deepEqual(posix.triggeredRules, ['unregistered-app-surface']);
    assert.equal(checkSyncAlignment({ changedFiles: [route, 'contracts\\runtime-api\\openapi.yaml'] }).ok, false);
  }
});

test('documentation, dotfiles, and archived changes do not satisfy governance requirements', () => {
  for (const [source, file] of [
    [route, 'contracts/runtime-api/fixtures/README.md'],
    [route, 'contracts/runtime-api/fixtures/notes.txt'],
    [cli, 'contracts/runtime-api/fixtures/README'],
    [cli, 'test-cases/cli-e2e/README'],
    [catalog, 'prototypes/mock-api/README.md'],
    [page, 'prototypes/tokens/README.md'],
    [page, 'prototypes/pages/README'],
    [page, 'prototypes/pages/.gitkeep'],
    [page, 'prototypes/pages/archive/page.html'],
    [route, 'openspec/specs/README.md'],
    [route, 'openspec/specs/runtime-api/notes.md'],
    [route, 'openspec/specs/runtime-api/.meta/config.yml'],
    [route, 'openspec/changes/008/README.md'],
    [route, 'openspec/changes/archive/2026-11-27-002-runtime-openapi-v1-migration/proposal.md'],
    [route, 'openspec/changes/Archive/specs/api/spec.md'],
    [route, 'openspec/specs/archive/spec.md'],
    [route, 'openspec/changes/008-real/specs/archive/spec.md'],
    [page, 'prototypes/pages/.meta/model.html'],
    [page, 'test-cases/client2-e2e/compiled-webui/README.md'],
    [cli, 'test-cases/cli-e2e/LEGACY-HELP-INVENTORY.md'],
    [route, 'test-cases/scenarios/README.md'],
    [route, 'test-cases/scenarios/.draft.yaml'],
    [catalog, 'test-cases/scenarios/nested/regression.yaml'],
  ]) {
    const result = checkSyncAlignment({ changedFiles: [source, file] });
    assert.equal(result.ok, false, file);
    assert.equal(result.waived, false, file);
    assert.match(result.violations[0], source === page ? /^client2-ui requires a change in/ : /requires a change in/, file);
  }
});

test('accepts matching OpenSpec domain specs and declared cross-surface proposals, while rejecting unrelated domains', () => {
  for (const file of [
    'openspec/specs/runtime-api/spec.md',
    'openspec/changes/008-sync/specs/runtime-api/spec.md',
  ]) {
    assert.deepEqual(checkSyncAlignment({ changedFiles: [route, file] }), {
      ok: true, triggeredRules: ['runtime-http'], violations: [], waived: false,
    }, file);
  }
  assert.deepEqual(checkSyncAlignment({
    changedFiles: [route, 'openspec/changes/008-sync/proposal.md'],
    declaredSurfaces: ['runtime-http', 'client2-host'],
  }), {
    ok: true, triggeredRules: ['runtime-http'], violations: [], waived: false,
  });
  for (const unrelated of [
    'openspec/specs/cli-and-mcp/spec.md',
    'openspec/changes/008-sync/specs/cli-and-mcp/spec.md',
    'openspec/changes/008-sync/proposal.md',
  ]) {
    const failed = checkSyncAlignment({ changedFiles: [route, unrelated] });
    assert.equal(failed.ok, false, unrelated);
    assert.match(failed.violations[0], /^runtime-http requires a change in/);
  }
});

test('Rust source names ending in test or tests still trigger governance rules', () => {
  for (const file of ['latest.rs', 'attest.rs', 'manifest.rs']) {
    const httpResult = checkSyncAlignment({ changedFiles: [route.replace('memories.rs', file)] });
    assert.deepEqual(httpResult.triggeredRules, ['runtime-http']);
    assert.equal(httpResult.ok, false);
    const catalogResult = checkSyncAlignment({ changedFiles: [`apps/runtime/crates/app/src/embedding/${file}`] });
    assert.deepEqual(catalogResult.triggeredRules, ['model-catalog']);
    assert.equal(catalogResult.ok, false);
  }
});

test('unit test changes do not trigger governance rules', () => {
  const changedFiles = [
    routeTest,
    route.replace('memories.rs', 'tests/memories.rs'),
    'apps/runtime/crates/app/src/embedding/tests.rs',
    'apps/runtime/crates/core-sdk/src/model_probe/test.rs',
    'apps/client2/internal/host/models_catalog_test.go',
    'apps/cli/cli/src/mcp/server_tests.rs',
    'apps/cli/crates/commands/src/rpc/tests.rs',
    ...['js', 'mjs', 'cjs', 'ts'].map((extension) => page.replace(/\.mjs$/, `.test.${extension}`)),
  ];
  assert.deepEqual(checkSyncAlignment({ changedFiles, prBody: waiver }), noTriggers);
});

test('accepts a standalone PR body waiver with a regression test', () => {
  const changedFiles = [route, page, routeTest];
  const expected = { ok: true, triggeredRules: ['runtime-http', 'client2-ui'], violations: [], waived: true };
  const stub = 'No-Drift: internal-bugfix (TODO)';
  for (const line of [
    waiver,
    `  - ${waiver.toLowerCase().replace('req-model-001', 'REQ-MODEL-001')}  `,
    `* ${waiver}`,
    `   ${waiver}`,
    'No-Drift: internal-bugfix (REQ-MODEL-001 See [doc](https://example.com/Foo_(bar)))',
    'No-Drift: internal-bugfix (REQ-MODEL-001 Fix stale state (retry path))',
    'No-Drift: internal-bugfix (L-012 Fix `stale()` panic)',
    'No-Drift: internal-bugfix (L-012 Fix `)` token handling)',
    'No-Drift: internal-bugfix (REQ-UI-001 Fix stale state\\))',
    'No-Drift: internal-bugfix (REQ-UI-001 Fix stale state\\\\)',
    'No-Drift: internal-bugfix (openspec/specs/runtime-api/spec.md Fix foo_bar_baz)',
    'No-Drift: internal-bugfix (REQ-CLI-001 Fix [odd)](url "title )"))',
    'No-Drift: internal-bugfix (REQ-STORE-001 ~~fix stale~~)',
    'No-Drift: internal-bugfix (REQ-GOV-001 `~~x~~`)',
    'No-Drift: internal-bugfix (REQ-GOV-001 abc&fjlig;)',
  ]) {
    const prBody = `<!--\r\n${stub}\r\n-->\r\n\`\`\`\r\n${stub}\r\n\`\`\`\r\nFixed a bug.\r\n${line}\r\nDetails.`;
    assert.deepEqual(checkSyncAlignment({ changedFiles, prBody }), expected, line);
  }
});

test('preserves raw waiver text and marks the boundaries of masked spans', () => {
  const prBody = '[ref]: /path\n\n- No-Drift: internal-bugfix (Fix `stale()` state)\n  Intro `first\n  next`';
  const { lines, refLabels } = extractVisibleWaiverLines(prBody);
  assert.deepEqual(refLabels, new Set(['ref']));
  assert.deepEqual(lines, [
    { raw: '[ref]: /path', masked: ' \x01' },
    { raw: '- No-Drift: internal-bugfix (Fix `stale()` state)', masked: '- No-Drift: internal-bugfix (Fix  \0 state)' },
    { raw: '  Intro `first', masked: '  Intro  \x01' },
    { raw: '  next`', masked: '   \x01' },
  ]);
  assert.equal(extractVisibleWaiverBody(prBody), lines.map((line) => line.masked).join('\n'));
});

test('renders only visible reason text without interpreting escapes or entities inside code', () => {
  for (const [rawInner, visibleText, hasRawHtml = false] of [
    ['Fix ` &nbsp;\\* ` \\&nbsp;', 'Fix &nbsp;\\* &nbsp;'],
    ['`   `', '   '],
    ['`  x  `', ' x '],
    ['Fix **bold _text_** foo_bar_baz *', 'Fix bold text foo_bar_baz *'],
    ['[![**a**][ref]](/path) [b][ref] [ref][] [ref]', 'a b ref ref'],
    ['&nbsp;&#32;&#x2003;&#65;&#x1f600;&other;', '\u00a0 \u2003A\u{1F600}&other;'],
    ['&amp;&DownBreve;&colon;&toString;', '&\u0311:&toString;'],
    ['<!-- hidden --><?test x?><![CDATA[ hidden ]]><!DOCTYPE x><b>text</b>', 'text', true],
  ]) {
    assert.deepEqual(extractWaiverReason(` \t(${rawInner})\t `, new Set(['ref'])), { rawInner, visibleText, hasRawHtml });
  }
});

test('renders deeply nested image labels', () => {
  const rawInner = `${'!['.repeat(8000)}stale${'](/x)'.repeat(8000)}`;
  assert.deepEqual(extractWaiverReason(`(${rawInner})`), { rawInner, visibleText: 'stale', hasRawHtml: false });
});

test('accepts a visible waiver outside an earlier HTML comment', () => {
  for (const prBody of [
    `The literal \`<!--\` opens a comment.\n\n${waiver}`,
    `The literal \`example\r\nwith <!--\` stays inline.\r\n\r\n${waiver}`,
    `> <!--\n\n${waiver}`,
    `   -     code\n      <!--\n  ${waiver}\n  -->`,
    `10.     code\n      <!--\n  ${waiver}\n  -->`,
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.deepEqual(result, { ok: true, triggeredRules: ['runtime-http'], violations: [], waived: true });
  }
});

test('accepts waivers after escaped openers, code spans, and blank HTML block boundaries', () => {
  const overlongLabel = '\u{1F600}'.repeat(1000);
  for (const prBody of [
    `![screenshot\n${waiver}\n][${overlongLabel}]\n\n[${overlongLabel}]: /preview.png`,
    `Intro \\\`\n${waiver}\n\``,
    `Intro \\<!--\n${waiver}`,
    `Intro <!--\n${waiver}`,
    `Intro \`foo\\\`\n${waiver}`,
    `<details>\n<summary>Info</summary>\n\n${waiver}\n\n</details>`,
    `Example ](dest(part)\n"\n${waiver}\n")`,
    `[label](dest\\ part\n"\n${waiver}\n")`,
    `[label](<dest\\\npart>\n"\n${waiver}\n")`,
    `\\[notlink](dest(part)\n"\n${waiver}\n")`,
    `\`[\` ](dest(part)\n"\n${waiver}\n")`,
    `[outer [inner](url)\n](dest "\n${waiver}\n")`,
    `[inner]: /url\n\n[outer [inner]\n](dest "\n${waiver}\n")`,
    `[outer [inner]\n](dest "\n${waiver}\n")\n\n[inner]: /url`,
    `[inner]: /url\n\n[outer [text][inner]\n](dest "\n${waiver}\n")`,
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.equal(result.ok, true, prBody);
    assert.equal(result.waived, true, prBody);
  }
});

test('preserves the boundaries of comments and fenced code blocks', () => {
  const stub = 'No-Drift: internal-bugfix (TODO)';
  for (const hidden of [`<!--\n\`\n~~~\n${stub}\n-->`, `~~~\n<!--\n${stub}\n~~~`]) {
    const prBody = `${hidden}\n\n${waiver}\n\nA stray \` stays visible.`;
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.deepEqual(result, { ok: true, triggeredRules: ['runtime-http'], violations: [], waived: true });
  }
});

test('accepts a visible waiver after indented code containing Markdown openers', () => {
  for (const prBody of [
    `    <!--\n\n${waiver}`,
    `<!-- note --> prose\n    <!--\n\n${waiver}`,
    `- - -\n    <!--\n\n${waiver}`,
    `Intro\n\n    <!--\n\n${waiver}`,
    `Intro\n2. literal\n\n    <!--\n\n${waiver}`,
    `Intro\n1. \n\n    <!--\n\n${waiver}`,
    `# Heading\n    <!--\n\n${waiver}`,
    `\t<!--\n\n${waiver}`,
    ` \t<!--\n\n${waiver}`,
    `Intro\n\n   \t<!--\n\n${waiver}`,
    `-     <!--\n\n${waiver}`,
    `-     first line\n      <!--\n\n${waiver}`,
    `-     first line\n\n      <!--\n\n${waiver}`,
    `10.     code\n        <!--\n\n${waiver}`,
    `    \`\`\`\n\n${waiver}`,
    `- item\n\n      <!--\n\n${waiver}`,
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.equal(result.ok, true, prBody);
    assert.equal(result.waived, true, prBody);
  }
});

test('accepts a visible waiver after a nested list fence closes', () => {
  for (const prBody of [
    `  - ~~~\n    code\n    ~~~\n\n${waiver}`,
    `- item\n  ~~~\n  code\n    ~~~\n\n${waiver}`,
  ]) {
    assert.deepEqual(checkSyncAlignment({ changedFiles: [route, routeTest], prBody }), {
      ok: true, triggeredRules: ['runtime-http'], violations: [], waived: true,
    }, prBody);
  }
});

test('accepts a visible waiver when a block interrupts an inline code span', () => {
  for (const prBody of [
    `Intro \`\n# Heading\n${waiver}\n\``,
    `Intro \`\n> Quote\n\n${waiver}\n\``,
    `Intro \`\n---\n${waiver}\n\``,
    `Intro \`\n1. Item\n${waiver}\n\``,
    `Intro \`\n- Item\n${waiver}\n\``,
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.equal(result.ok, true, prBody);
    assert.equal(result.waived, true, prBody);
  }
});

test('ignores waivers outside a single standalone PR body line', () => {
  const label = '\u{1F600}'.repeat(500);
  for (const input of [
    { prBody: null },
    { commitMessages: `Fix stale state\n\n- ${waiver}` },
    { prBody: `Fixed a bug. ${waiver}` },
    { prBody: `Intro\u2028${waiver}` },
    { prBody: `Intro\u2029${waiver}` },
    { prBody: waiver.replace(': ', ':\n') },
    { prBody: `    ${waiver}` },
    { prBody: `\t${waiver}` },
    { prBody: ` \t${waiver}` },
    { prBody: `-     ${waiver}` },
    { prBody: `-\t${waiver}` },
    { prBody: `-${waiver}` },
    { prBody: `-     code\n    <!--\n  ${waiver}\n  -->` },
    { prBody: `<!-- comment -->${waiver}` },
    { prBody: `<!--\n${waiver}\n-->` },
    { prBody: `Intro <span data-example="\n${waiver}\n">example</span>` },
    { prBody: `<span>${waiver}</span>` },
    { prBody: `[see](https://example.com "\n${waiver}\n")` },
    { prBody: `[label](dest(part)\n"\n${waiver}\n")` },
    { prBody: `[label](dest(a(b))\n"\n${waiver}\n")` },
    { prBody: `![screenshot\n${waiver}\n](/preview.png)` },
    { prBody: `![screenshot\n${waiver}\n][img]\n\n[img]: /preview.png` },
    { prBody: `![screenshot\n${waiver}\n][${label}]\n\n[${label}]: /preview.png` },
    { prBody: `![${waiver}](/preview.png)` },
    { prBody: `[click\n${waiver}\n](/preview.png)` },
    { prBody: `[click\n${waiver}\n][${label}]\n\n[${label}]: /preview.png` },
    { prBody: `![preview\n${waiver}\n][ss]\n\n[\u1E9E]: /preview.png` },
    { prBody: `[preview\n${waiver}\n][ss]\n\n[\u1E9E]: /preview.png` },
    { prBody: `![preview\n${waiver}\n][\u1E9E]\n\n[SS]: /preview.png` },
    { prBody: `![preview\n${waiver}\n][\u00A0]\n\n[\u00A0]: /preview.png` },
    { prBody: `![outer [inner](url)\n](dest "\n${waiver}\n")` },
    { prBody: `![<https://example.com/a]>](dest "\n${waiver}\n")` },
    { prBody: `[inner]: /url\n\n![outer [inner]\n](dest "\n${waiver}\n")` },
    { prBody: `[inner]: </url>"text"\n\n[outer [inner]\n](dest "\n${waiver}\n")` },
    { prBody: `[ref]: https://example.com "\n${waiver}\n"` },
    { prBody: `[ref]: dest(part)\n"\n${waiver}\n"` },
    { prBody: `[${waiver}]: /url\n\n[x][\n${waiver}\n]` },
    { prBody: `[${waiver}]: /url\n\n![x][\n${waiver}\n]` },
    { prBody: `<pre>\n${waiver}\n</pre>` },
    { prBody: `<pre>\n\n${waiver}\n</pre>` },
    { prBody: `<div>\n${waiver}\n</div>` },
    { prBody: `Intro \\\\\`\n${waiver}\n\`` },
    { prBody: `Intro\n    <!--\n${waiver}\n-->` },
    { prBody: `Intro\n \t<!--\n${waiver}\n-->` },
    { prBody: `<!--\n${waiver}` },
    { prBody: `Intro \`\n\n<!--\nA stray \`\n${waiver}\n-->` },
    { prBody: `Intro \`\n<!--\nA stray \`\n${waiver}\n-->` },
    { prBody: `\`\`\`markdown\n${waiver}\n\`\`\`` },
    { prBody: `\`\`\`lang\u2028info\n${waiver}\n\`\`\`` },
    { prBody: `\`\`\`lang\u2029info\n${waiver}\n\`\`\`` },
    { prBody: `~~~lang\u2028info\n${waiver}\n~~~` },
    { prBody: `~~~lang\u2029info\n${waiver}\n~~~` },
    { prBody: `\`\`\`\n    \`\`\`\n${waiver}\n\`\`\`` },
    { prBody: `~~~~\n~~~\n${waiver}\n~~~~` },
    { prBody: `- ~~~\n  ${waiver}\n  ~~~` },
    { prBody: `- ~~~\n      ~~~\n  ${waiver}\n  ~~~` },
    { prBody: `- ~~~\nexample\n~~~\n${waiver}\n~~~` },
    { prBody: `- ~~~\n\n~~~\n${waiver}\n~~~` },
    { prBody: `Example \`\n~~~\n\`\n${waiver}\n~~~` },
    { prBody: `\`\`\`\n${waiver}` },
    { prBody: `Text \`\`example\n${waiver}\nexample\`\`.` },
    { prBody: `Text \`example\n\` ${waiver}` },
    { prBody: `- item\n  ~~~\n  code\n~~~\n${waiver}\n~~~` },
    { prBody: `Intro \`\n${waiver}\n2. literal\`` },
    { prBody: `> Intro \`\n${waiver}\n> end \`` },
    { prBody: `- > Intro \`\n  ${waiver}\n  > end \`` },
    { prBody: `> Quote\n${waiver}` },
    { prBody: `- item\n\n    <!--\n  ${waiver}\n  -->` },
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], ...input });
    assert.equal(result.ok, false, input.prBody);
    assert.equal(result.waived, false, input.prBody);
    assert.match(result.violations[0], /^runtime-http/, input.prBody);
  }
});

test('recognizes the supported regression test paths', () => {
  for (const regression of [
    'test-cases/scenarios/regression.yaml', 'test-cases/cli-e2e/regression.py', 'tests/regression.rs',
    'tests.rs', 'test.rs', 'entry_tests.rs', 'entry_test.go',
    'entry.test.js', 'entry.test.mjs', 'entry.test.cjs', 'entry.test.ts', 'scripts/test-entry.mjs', 'test-entry.cjs',
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, regression], prBody: waiver });
    assert.equal(result.waived, true, regression);
  }
});

test('a declared waiver without a regression test fails even with governance changes', () => {
  for (const nonTest of ['docs/test-plan.md', 'test-cases/README.md', 'latest.rs', 'test-cases/scenarios/.draft.yaml', 'archive/repro.test.mjs']) {
    for (const supporting of [[], ['contracts/runtime-api/openapi.yaml']]) {
      const result = checkSyncAlignment({ changedFiles: [cli, nonTest, ...supporting], prBody: waiver });
      assert.equal(result.ok, false);
      assert.equal(result.waived, false);
      assert.match(result.violations[0], /fail-first regression test/);
    }
  }
});

test('deleted regression tests do not support a waiver', () => {
  const result = checkSyncAlignment({ changedFiles: [route], deletedFiles: [routeTest], prBody: waiver });
  assert.equal(result.ok, false);
  assert.equal(result.waived, false);
  assert.match(result.violations[0], /fail-first regression test/);
});

test('deleted files trigger governance checks but cannot satisfy them', () => {
  const openApi = 'contracts/runtime-api/openapi.yaml';
  for (const input of [
    { changedFiles: [route], deletedFiles: [openApi] },
    { changedFiles: [], deletedFiles: [route] },
  ]) {
    const result = checkSyncAlignment(input);
    assert.equal(result.ok, false);
    assert.deepEqual(result.triggeredRules, ['runtime-http']);
    assert.match(result.violations[0], /^runtime-http/);
  }

  const result = checkSyncAlignment({ changedFiles: [route, routeTest], deletedFiles: [openApi], prBody: waiver });
  assert.equal(result.ok, false);
  assert.equal(result.waived, false);
  assert.match(result.violations[0], /governance changes/);
});

test('accepts angle-bracketed Markdown link destinations and autolinks in waiver reasons', () => {
  for (const prBody of [
    'No-Drift: internal-bugfix (REQ-MODEL-001 [stale](<https://example.com>))',
    'No-Drift: internal-bugfix (L-013 See <https://example.com>)',
  ]) {
    const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
    assert.equal(result.ok, true, prBody);
    assert.equal(result.waived, true, prBody);
  }
});

test('a waiver requires a complete, standalone reason on every declaration line', () => {
  for (const reason of [
    '(<reason>)', '()', '(     )', '( tiny )', '(a b c)', '(one\ntwo)', 'Fix stale state', '(Fix stale state) trailing prose',
    '(Fix <insert reason>)', '(Explain <reason> clearly)', '(Fix <...>)', '(TODO: explain the fix)', '(Details tBd)',
    '(T&#79;DO: explain the fix)', '(*TO*DO: explain the fix)', '(&lt;reason&gt;)', '(&#60;reason&#62;)',
    '(T&#x200B;ODO: explain)', '(T&ZeroWidthSpace;ODO: explain)', '(T\u034fODO: explain)',
    '(T&#xFE0F;ODO: explain)', '(T&zwj;ODO: explain)',
    '(T&DownBreve;ODO: explain)', '(&DownBreve;&DownBreve;&DownBreve;&DownBreve;&DownBreve;)',
    '(TODO&colon; explain)', '(&amp;&amp;&amp;&amp;)',
    '(TODO&Tab;explain)', '(TODO&NewLine;explain)', '(TODO\texplain)', '(TODO&#11;explain)', '(TODO&#12;explain)',
    '(Replace this Placeholder)', '(Fix ) trailing)', '(Fix stale state (retry path)', '(Fix stale state) (extra)',
    '(Fix stale state\\)', '([x](https://example.com/long))', '(`a`)', '(**x**)',
    '(Fix stale state) `trailing`', '(Fix stale state) <!-- note -->', '(Fix `unclosed)\nnext line`',
    '([x][long])\n\n[long]: https://example.com/long-url',
    '(![x](https://example.com/long))', '(&nbsp;&#32;&#x2003;&Tab;)', '(x <!-- hidden text -->)',
    '(*abcd\u2028*)', '(_abcd\u2029_)',
    '(abcd&NonBreakingSpace;)', '(abcd&Tab;)', '(abcd&ZeroWidthSpace;)', '(abcd&#x200b;)', '(abcd\u200b)',
    '(abcd\u034f)', '(abcd&#xFE0F;)', '(~~x~~)', '(~x~)',
    '(\u0915\u093e\u0915\u093ex)', '(\u0915&#x093E;\u0915&#x093E;x)', '(abcd&#x093E;)', '(abcd &#x093E;)',
    '(abc&#x1F469;&#x200D;&#x1F4BB;)', '(abc&#x1F469;&zwj;&#x1F4BB;)', '(abc\u{1F469}\u200d\u{1F4BB})',
    '(abc&#x2764;&#xFE0F;&#x200D;&#x1F525;)', '(abcd&zwj;)', '(abcd &zwj;)',
  ]) {
    const invalid = `No-Drift: internal-bugfix ${reason}`;
    for (const prBody of [invalid, `${waiver}\n${invalid}`, `${invalid}\n${waiver}`]) {
      const result = checkSyncAlignment({ changedFiles: [route, routeTest], prBody });
      assert.equal(result.ok, false, prBody);
      assert.equal(result.waived, false, prBody);
      assert.match(result.violations[0], /reason of at least five non-whitespace characters/);
    }
  }
});

test('rejects a waiver when a contract, spec, or prototype changes', () => {
  for (const [source, supporting] of [
    [route, 'contracts/runtime-api/openapi.yaml'],
    [route, 'contracts/core-abi/README.md'],
    [route, 'contracts/core-abi/v1.md'],
    [route, 'contracts/core-abi/header.h'],
    [route, 'contracts/runtime-api/fixtures/README.json'],
    [page, 'prototypes/pages/README.html'],
    [route, 'openspec/config.yaml'],
    [route, 'openspec/changes/008/README.md'],
    [route, 'openspec/specs/runtime-api/README.md'],
    [route, 'openspec/specs/runtime-api/spec.md'],
    [catalog, 'prototypes/mock-api/catalog.json'],
    [catalog, 'prototypes/UI_PREVIEW_SPEC.md'],
  ]) {
    const result = checkSyncAlignment({ changedFiles: [source, routeTest, supporting], prBody: waiver });
    assert.equal(result.ok, false, supporting);
    assert.equal(result.waived, false, supporting);
    assert.match(result.violations[0], /governance changes/);
  }
  const result = checkSyncAlignment({ changedFiles: [route, routeTest, 'contracts\\runtime-api\\openapi.yaml'], prBody: waiver });
  if (process.platform === 'win32') {
    assert.equal(result.ok, false);
    assert.match(result.violations[0], /governance changes/);
  } else {
    assert.equal(result.waived, true);
  }
});

test('allows a waiver alongside ordinary documentation changes', () => {
  const changedFiles = [
    route, routeTest, 'contracts/runtime-api/README.md', 'contracts/OPENAPI_MIGRATION_PLAYBOOK.md',
    'openspec/ROADMAP.md', 'openspec/FEATURE_LIFECYCLE.md', 'prototypes/mock-api/README.md',
    'openspec/README', 'openspec/reference.txt', 'contracts/README', 'prototypes/README',
  ];
  assert.equal(checkSyncAlignment({ changedFiles, prBody: waiver }).waived, true);
});

test('core-engine, runtime-storage, and client2-host require matching governance sync', () => {
  for (const [id, source, support, testFile] of [
    ['core-engine', 'apps/core/crates/memory-core/src/lib.rs', 'contracts/core-abi/README.md', 'apps/core/crates/memory-core/src/lib_test.rs'],
    ['runtime-storage', 'apps/runtime/crates/storage/src/lib.rs', 'test-cases/fixtures/db/v1.sqlite', 'apps/runtime/crates/storage/src/lib_test.rs'],
    ['client2-host', 'apps/client2/internal/host/manager.go', 'contracts/runtime-api/openapi.yaml', 'apps/client2/internal/host/manager_test.go'],
  ]) {
    assert.deepEqual(checkSyncAlignment({ changedFiles: [source] }).triggeredRules, [id]);
    assert.equal(checkSyncAlignment({ changedFiles: [source] }).ok, false);
    assert.equal(checkSyncAlignment({ changedFiles: [source, support] }).ok, true);
    assert.equal(checkSyncAlignment({ changedFiles: [testFile] }).triggeredRules.length, 0);
  }
});
