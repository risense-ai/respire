const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { pathToFileURL } = require('node:url');

const root = path.resolve(__dirname, '..');
const frontend = path.join(root, 'internal/desktop/frontend');

async function testOverlappingTokenRefresh(mcpPanel) {
  class Element {
    nodes = new Map();
    handlers = new Map();
    dataset = {};
    isConnected = true;
    hidden = true;
    innerHTML = '';
    querySelector(selector) {
      if (!this.nodes.has(selector)) this.nodes.set(selector, new Element());
      return this.nodes.get(selector);
    }
    append(node) { this.child = node; }
    replaceChildren() { this.innerHTML = ''; }
    addEventListener(name, handler) { this.handlers.set(name, handler); }
    removeEventListener(name) { this.handlers.delete(name); }
  }
  const previousDocument = global.document, previousFetch = global.fetch;
  global.document = { createElement: () => new Element(), querySelector: () => null };
  const token = 'fixture-once-token-for-overlapping-refresh';
  global.fetch = async (url) => ({ ok: true, json: async () => ({ ok: true,
    result: url === '/api/lan-token-reset' ? { token } : { mcp: {} },
  }) });
  let panel;
  try {
    const root = new Element();
    let release, entered;
    const pending = new Promise(resolve => { release = resolve; });
    const started = new Promise(resolve => { entered = resolve; });
    const ctx = {
      desktop: { lan: { lanTokenSource: 'none' } },
      async refresh() {
        panel.update({ lanTokenSource: 'none' });
        entered();
        await pending;
        ctx.desktop.lan = { lanTokenSource: 'hash' };
        panel.update();
      },
    };
    panel = mcpPanel(root, ctx);
    await panel.refresh({});
    const button = { hasAttribute: name => name === 'data-lan-token-reset', matches: () => false };
    const clicked = root.child.handlers.get('click')({ target: { closest: () => button } });
    await started;
    const once = root.child.querySelector('[data-lan-token-once]');
    try {
      assert.equal(once.hidden, false, 'stale refresh must not hide the one-time token');
      assert.ok(once.innerHTML.includes(`>${token}</pre>`), 'exact token must remain displayed');
    } finally { release(); await clicked; }
    assert.equal(once.hidden, false);
    assert.ok(once.innerHTML.includes(`>${token}</pre>`));
    assert.equal(root.child.querySelector('[data-lan-token-revoke]').disabled, false);
    panel.update({ lanTokenSource: 'none' });
    assert.equal(once.hidden, true, 'later revocation must still clear the token');
    assert.equal(once.innerHTML, '');
  } finally {
    panel?.dispose();
    global.document = previousDocument;
    global.fetch = previousFetch;
  }
  console.log('settings lan panel: overlapping token refresh passed');
}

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
  await testOverlappingTokenRefresh(lanModule.mcpPanel);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
