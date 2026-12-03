const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { pathToFileURL } = require('node:url');

const root = path.resolve(__dirname, '..');
const frontend = path.join(root, 'internal/desktop/frontend');
const read = (rel) => fs.readFileSync(path.join(frontend, rel), 'utf8');

async function main() {
  const mod = await import(pathToFileURL(path.join(frontend, 'pages/settings-remote.js')).href);
  const { remoteRows } = mod;
  const identity = (s) => s;

  const localRows = remoteRows({ mode: 'local' }, identity);
  assert.deepEqual(localRows, [['Runtime mode', 'Local Runtime']]);

  const remoteConnected = remoteRows({
    mode: 'remote',
    remoteUrl: 'http://192.168.1.10:15169',
    tokenConfigured: true,
    connected: true,
  }, identity);
  assert.deepEqual(remoteConnected, [
    ['Runtime mode', 'Remote Runtime'],
    ['Remote URL', 'http://192.168.1.10:15169'],
    ['Remote token', 'Saved in OS keyring'],
    ['Connection', 'Connected'],
  ]);

  const remoteError = remoteRows({
    mode: 'remote',
    remoteUrl: 'http://192.168.1.10:15169',
    tokenConfigured: false,
    connected: false,
    lastError: 'Remote Runtime rejected the LAN token (401)',
  }, identity);
  assert.ok(remoteError.some(([k, v]) => k === 'Last error' && v.includes('401')));

  const settingsJs = read('pages/settings.js');
  assert.match(settingsJs, /remotePanel\(/, 'settings.js must instantiate remotePanel');
  assert.match(settingsJs, /remote\.update\(/, 'settings.js must update remote panel from state.remote');

  const remoteJs = read('pages/settings-remote.js');
  assert.ok(!/localStorage|sessionStorage/.test(remoteJs), 'settings-remote.js must never store tokens in web storage');
  assert.match(remoteJs, /data-remote-url/, 'Remote URL input missing');
  assert.match(remoteJs, /data-remote-token/, 'Remote token input missing');

  const i18nJs = read('ui/i18n.js');
  for (const label of [
    'Remote Runtime',
    'Local Runtime',
    'Connection mode',
    'Runtime mode',
    'Remote URL',
    'Remote token',
    'Saved in OS keyring',
    'Save & Connect',
    'Clear Saved Token',
    'Connected',
    'Disconnected',
    'Last error',
  ]) {
    assert.ok(i18nJs.includes(`["${label}",`), `missing i18n entry for ${label}`);
  }

  console.log('settings remote panel: 3 cases passed');
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
