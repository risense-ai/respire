const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { pathToFileURL } = require('node:url');

const root = path.resolve(__dirname, '..');
const frontend = path.join(root, 'internal/desktop/frontend');

async function main() {
  const lanModule = await import(pathToFileURL(path.join(frontend, 'ui/mcp-panel.js')).href);
  const { EN_TO_ZH } = await import(pathToFileURL(path.join(frontend, 'ui/i18n.js')).href);
  const { lanRows } = lanModule;
  const identity = (s) => s;

  const cases = [
    {
      snapshot: { lanEnabled: false, lanConfigured: false, lanTokenSource: 'none' },
      expect: [['LAN listener', 'Disabled (127.0.0.1 only)'], ['Access token', 'Not configured']],
    },
    {
      snapshot: { lanEnabled: true, lanConfigured: true, lanTokenSource: 'hash' },
      expect: [['LAN listener', 'Enabled (0.0.0.0)'], ['Access token', 'Configured (stored hash)']],
    },
    {
      snapshot: { lanEnabled: false, lanConfigured: true, lanTokenSource: 'env' },
      expect: [['LAN listener', 'Configured (pending restart)'], ['Access token', 'Configured (environment variable)']],
    },
    {
      snapshot: { lanEnabled: true, lanConfigured: false, lanTokenSource: 'invalid' },
      expect: [['LAN listener', 'Disabled (pending restart)'], ['Access token', 'Invalid configuration']],
    },
  ];

  for (const item of cases) {
    const rows = lanRows(item.snapshot, identity);
    assert.equal(rows.length, 2);
    for (const [k, v] of item.expect) {
      assert.ok(rows.some(([rk, rv]) => rk === k && rv === v), `missing ${k}: ${v} in ${JSON.stringify(rows)}`);
    }
  }

  assert.equal(fs.existsSync(path.join(frontend, 'pages/settings-lan.js')), false);
  assert.deepEqual(lanRows(), cases[0].expect);
  assert.deepEqual(lanRows({ lanTokenSource: 'future' }), cases[0].expect);
  for (const item of cases) {
    const translated = lanRows(item.snapshot, label => EN_TO_ZH.get(label));
    assert.deepEqual(translated, item.expect.map(row => row.map(label => EN_TO_ZH.get(label))));
    for (const [k, v] of item.expect) {
      assert.ok(EN_TO_ZH.get(k), `missing i18n entry for ${k}`);
      assert.ok(EN_TO_ZH.get(v), `missing i18n entry for ${v}`);
    }
  }
  for (const label of [
    'MCP & LAN Access',
    'Allow LAN devices & Agents',
    'Localhost connects without a token; when enabled, other LAN machines or Agents can connect using an access token.',
    'Generate / Reset LAN Token',
    'Revoke LAN Token',
    'Copy token',
    'Dismiss',
  ]) {
    assert.ok(EN_TO_ZH.get(label), `missing i18n entry for ${label}`);
  }

  console.log(`settings lan panel: ${cases.length} cases passed`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
