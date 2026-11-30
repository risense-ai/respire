import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkFeatureInventory } from './check-feature-inventory.mjs';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));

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

  // Documenting explicit REMOVED Requirements unlocks the ratchet
  write(
    'openspec/changes/010-retire/specs/governance/spec.md',
    '## REMOVED Requirements\n- REQ-MODEL-001\n- models\n- test-cases/scenarios/001-health.yaml\n- min_openapi_routes\n',
  );
  const allowed = checkFeatureInventory(root, { baseInventory });
  assert.equal(allowed.ok, true, allowed.errors.join('\n'));
});
