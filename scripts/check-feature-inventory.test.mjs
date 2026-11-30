import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkFeatureInventory, countOpenApiRoutes, loadBaseInventory } from './check-feature-inventory.mjs';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const inventoryScript = fileURLToPath(new URL('./check-feature-inventory.mjs', import.meta.url));

function makeFixtureRepo(t) {
  const root = mkdtempSync(join(tmpdir(), 'respire-feature-inv-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (rel, content) => {
    const full = join(root, rel);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content, 'utf8');
  };
  write('contracts/runtime-api/openapi.yaml', 'openapi: 3.1.0\npaths:\n  /v1/health:\n    get:\n      summary: ok\n  /v1/models:\n    get:\n      summary: ok\n');
  write('apps/runtime/scripts/v1-reviewed-route-gaps.json', '[]\n');
  write('test-cases/cli-e2e/legacy-help-inventory.json', JSON.stringify({ top: ['recall', 'remember', 'status'] }));
  write('prototypes/pages/models.html', '<html></html>\n');
  write('apps/client2/internal/desktop/frontend/pages/models.js', 'export {};\n');
  write('test-cases/scenarios/001-health.yaml', 'id: 001\n');
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Catalog\n');
  const inventory = {
    schema: 1,
    min_openapi_routes: 2,
    openapi_contract: 'contracts/runtime-api/openapi.yaml',
    reviewed_route_gaps: 'apps/runtime/scripts/v1-reviewed-route-gaps.json',
    cli_help_inventory: 'test-cases/cli-e2e/legacy-help-inventory.json',
    min_cli_top_commands: 3,
    client2_views: {
      models: {
        prototype: 'prototypes/pages/models.html',
        module: 'apps/client2/internal/desktop/frontend/pages/models.js',
      },
    },
    core_scenarios: ['test-cases/scenarios/001-health.yaml'],
    requirements: {
      'REQ-MODEL-001': {
        spec: 'openspec/specs/model-lifecycle/spec.md',
        surface: 'model-catalog',
        proofs: ['test-cases/scenarios/001-health.yaml'],
      },
    },
  };
  write('openspec/feature-inventory.json', JSON.stringify(inventory, null, 2));
  return { root, write, inventory };
}

test('current repository passes feature inventory parity check', () => {
  const result = checkFeatureInventory(repoRoot);
  assert.equal(result.ok, true, result.errors.join('\n'));
  assert.ok(result.stats.requirements >= 20);
  assert.equal(result.stats.client2Views, 16);
  assert.ok(result.stats.openApiRoutes >= 46);
});

test('detects unregistered canonical REQ-* tags and missing proof files', (t) => {
  const { root, write } = makeFixtureRepo(t);
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n### Requirement: [REQ-MODEL-001] Catalog\n### Requirement: [REQ-MODEL-002] Unregistered\n');
  const unregistered = checkFeatureInventory(root);
  assert.equal(unregistered.ok, false);
  assert.match(unregistered.errors[0], /REQ-MODEL-002.*not registered/);
});

test('ratchet blocks silent removal of requirements, views, scenarios, and route floor', (t) => {
  const { root, write, inventory } = makeFixtureRepo(t);
  const baseInventory = structuredClone(inventory);

  // Remove requirement and view without REMOVED Requirements OpenSpec delta
  write('openspec/specs/model-lifecycle/spec.md', '# Model\n');
  delete inventory.requirements['REQ-MODEL-001'];
  delete inventory.client2_views.models;
  inventory.core_scenarios = [];
  inventory.min_openapi_routes = 1;
  write('openspec/feature-inventory.json', JSON.stringify(inventory, null, 2));

  const blocked = checkFeatureInventory(root, { baseInventory });
  assert.equal(blocked.ok, false);
  assert.ok(blocked.errors.some((e) => /REQ-MODEL-001/.test(e)));
  assert.ok(blocked.errors.some((e) => /Client2 view 'models'/.test(e)));
  assert.ok(blocked.errors.some((e) => /001-health\.yaml/.test(e)));
  assert.ok(blocked.errors.some((e) => /min_openapi_routes/.test(e)));

  // Substring match (REQ-MODEL-0010, models-page) must NOT satisfy removal ratchet
  write(
    'openspec/changes/010-retire/specs/governance/spec.md',
    '### REMOVED Requirements\n- REQ-MODEL-0010\n- models-page\n',
  );
  const partialBlocked = checkFeatureInventory(root, { baseInventory });
  assert.equal(partialBlocked.ok, false);
  assert.ok(partialBlocked.errors.some((e) => /REQ-MODEL-001/.test(e)));
  assert.ok(partialBlocked.errors.some((e) => /Client2 view 'models'/.test(e)));

  // Documenting explicit ### REMOVED Requirements with exact tokens unlocks the ratchet when changed in this diff
  write(
    'openspec/changes/010-retire/specs/governance/spec.md',
    '### REMOVED Requirements\n- REQ-MODEL-001\n- models\n- test-cases/scenarios/001-health.yaml\n- min_openapi_routes\n',
  );
  // Stale untouched change file (not in changedSpecFiles) MUST NOT authorize removal
  const staleBlocked = checkFeatureInventory(root, { baseInventory, changedSpecFiles: [] });
  assert.equal(staleBlocked.ok, false);
  assert.ok(staleBlocked.errors.some((e) => /REQ-MODEL-001/.test(e)));

  const allowed = checkFeatureInventory(root, {
    baseInventory,
    changedSpecFiles: ['openspec/changes/010-retire/specs/governance/spec.md'],
  });
  assert.equal(allowed.ok, true, allowed.errors.join('\n'));
});

test('prose cross-references to [REQ-*] do not fail as duplicate definitions', (t) => {
  const { root, write } = makeFixtureRepo(t);
  write(
    'openspec/specs/model-lifecycle/spec.md',
    '# Model\n### Requirement: [REQ-MODEL-001] Catalog\nSee also [REQ-MODEL-001] for details.\n',
  );
  write(
    'openspec/specs/desktop-ui/spec.md',
    '# UI\nCross-references [REQ-MODEL-001] without redefining it.\n',
  );
  const ok = checkFeatureInventory(root);
  assert.equal(ok.ok, true, ok.errors.join('\n'));

  // Actual duplicate heading definition across two specs MUST still fail
  write(
    'openspec/specs/desktop-ui/spec.md',
    '# UI\n### Requirement: [REQ-MODEL-001] Duplicate heading\n',
  );
  const dup = checkFeatureInventory(root);
  assert.equal(dup.ok, false);
  assert.match(dup.errors[0], /Duplicate requirement tag \[REQ-MODEL-001\]/);
});

test('loadBaseInventory fails closed on unreachable SHA or malformed base JSON', (t) => {
  const bogus = spawnSync(
    process.execPath,
    [inventoryScript, '--base', '000000000000000000000000000000000000dead'],
    { cwd: repoRoot, encoding: 'utf8' },
  );
  assert.equal(bogus.status, 1, bogus.stdout);
  assert.match(bogus.stderr, /Cannot read base commit/);

  const { root, write } = makeFixtureRepo(t);
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
  git('init', '--quiet', '-b', 'main', '--object-format=sha1');
  git('config', 'user.name', 'Test');
  git('config', 'user.email', 'test@example.invalid');
  write('openspec/feature-inventory.json', '{not valid json');
  git('add', 'openspec/feature-inventory.json');
  git('commit', '--quiet', '-m', 'chore: malformed base inventory');
  const badBase = git('rev-parse', 'HEAD');
  assert.throws(() => loadBaseInventory(root, badBase), /Malformed openspec\/feature-inventory\.json/);
  const treeSha = git('rev-parse', 'HEAD^{tree}');
  assert.throws(() => loadBaseInventory(root, treeSha), /expected a commit/);
});

test('countOpenApiRoutes handles arbitrary indentation and non-v1 paths', () => {
  const yaml = [
    'openapi: 3.1.0',
    'paths:',
    '    /health:',
    '        get:',
    '            summary: ok',
    '    "/v1/models":',
    '        get:',
    '            summary: list',
    '        post:',
    '            summary: create',
    'components:',
    '    schemas: {}',
  ].join('\n');
  assert.equal(countOpenApiRoutes(yaml), 3);
});
