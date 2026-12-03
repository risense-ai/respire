const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { pathToFileURL } = require('node:url');

const root = path.resolve(__dirname, '..');
const frontend = path.join(root, 'internal/desktop/frontend');
const read = (rel) => fs.readFileSync(path.join(frontend, rel), 'utf8');

async function main() {
  const lanModule = await import(pathToFileURL(path.join(frontend, 'pages/settings-lan.js')).href);
  const { lanRows } = lanModule;
  const identity = (s) => s;

  const cases = [
    {
      snapshot: { lanEnabled: false, lanConfigured: false, lanTokenSource: 'none' },
      expect: [['LAN status', 'Disabled (127.0.0.1 only)'], ['LAN token', 'Not configured']],
    },
    {
      snapshot: { lanEnabled: true, lanConfigured: true, lanTokenSource: 'hash' },
      expect: [['LAN status', 'Enabled (0.0.0.0)'], ['LAN token', 'Configured (stored hash)']],
    },
    {
      snapshot: { lanEnabled: false, lanConfigured: true, lanTokenSource: 'env' },
      expect: [['LAN status', 'Configured (pending restart)'], ['LAN token', 'Configured (environment variable)']],
    },
    {
      snapshot: { lanEnabled: true, lanConfigured: false, lanTokenSource: 'invalid' },
      expect: [['LAN status', 'Disabled (pending restart)'], ['LAN token', 'Invalid configuration']],
    },
  ];

  for (const item of cases) {
    const rows = lanRows(item.snapshot, identity);
    assert.equal(rows.length, 2);
    for (const [k, v] of item.expect) {
      assert.ok(rows.some(([rk, rv]) => rk === k && rv === v), `missing ${k}: ${v} in ${JSON.stringify(rows)}`);
    }
  }

  const settingsJs = read('pages/settings.js');
  assert.match(settingsJs, /lanPanel\(/, 'settings.js must instantiate lanPanel');
  assert.match(settingsJs, /lan\.update\(/, 'settings.js must update lan panel from state.lan');

  const lanJs = read('pages/settings-lan.js');
  assert.ok(!/localStorage|sessionStorage/.test(lanJs), 'settings-lan.js must never persist LAN tokens in web storage');
  assert.match(lanJs, /data-lan-toggle/, 'LAN toggle missing');
  assert.match(lanJs, /data-lan-token-reset/, 'LAN token reset button missing');
  assert.match(lanJs, /data-lan-token-revoke/, 'LAN token revoke button missing');
  assert.match(lanJs, /data-lan-token-once/, 'One-time token container missing');

  const i18nJs = read('ui/i18n.js');
  for (const item of cases) {
    for (const [k, v] of item.expect) {
      assert.ok(i18nJs.includes(`["${k}",`), `missing i18n entry for ${k}`);
      assert.ok(i18nJs.includes(`["${v}",`), `missing i18n entry for ${v}`);
    }
  }
  for (const label of [
    'LAN Sharing',
    'Allow LAN access (0.0.0.0)',
    'Generate / Reset LAN Token',
    'Revoke LAN Token',
    'Copy token',
    'Dismiss',
  ]) {
    assert.ok(i18nJs.includes(`["${label}",`), `missing i18n entry for ${label}`);
  }

  console.log(`settings lan panel: ${cases.length} cases passed`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
