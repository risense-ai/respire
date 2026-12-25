const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const frontend = path.resolve(__dirname, '../internal/desktop/frontend');
const source = fs.readFileSync(path.join(frontend, 'ui/telemetry.js'), 'utf8');
function fixture() {
  let now = 0;
  const events = [];
  const { telemetryView } = new Function('performance', 'fetch',
    source.replace(/^export /gm, '') + '\nreturn {telemetryView};')(
    { now: () => now },
    (_url, options) => { events.push(JSON.parse(options.body)); return Promise.resolve(); },
  );
  const ctx = { desktop: { preferences: {} } };
  return { ctx, events, track: telemetryView(ctx), advance(seconds) { now += seconds * 1000; } };
}

test('opt-out discards the current interval and same-view opt-in starts fresh', () => {
  const f = fixture();
  f.track('settings');
  f.advance(1);
  f.ctx.desktop.preferences.telemetryEnabled = false;
  f.track('settings');
  f.advance(600);
  f.track('settings');
  assert.equal(f.events.length, 1, 'opting out must not send a dwell event');
  f.ctx.desktop.preferences.telemetryEnabled = true;
  f.track('settings');
  f.advance(2);
  f.track('overview');
  assert.deepEqual(f.events, [
    { kind: 'view', name: 'settings', dwellSec: 0, open: true },
    { kind: 'view', name: 'settings', dwellSec: 0, open: true },
    { kind: 'view', name: 'settings', dwellSec: 2, open: false },
    { kind: 'view', name: 'overview', dwellSec: 0, open: true },
  ]);
});

test('disabled navigation and unknown preferences never accumulate a visit', () => {
  const f = fixture();
  f.ctx.desktop = null;
  f.track('settings');
  f.advance(600);
  f.ctx.desktop = { preferences: { telemetryEnabled: false } };
  f.track('quickpanel');
  f.advance(600);
  assert.deepEqual(f.events, []);
  f.ctx.desktop.preferences.telemetryEnabled = true;
  f.track('quickpanel');
  f.advance(2);
  f.track();
  assert.deepEqual(f.events, [
    { kind: 'view', name: 'quickpanel', dwellSec: 0, open: true },
    { kind: 'view', name: 'quickpanel', dwellSec: 2, open: false },
  ]);
});

test('repeated preference refreshes preserve an enabled interval and hidden time is excluded', () => {
  const f = fixture();
  f.track('settings');
  f.advance(2);
  f.track('settings');
  f.advance(3);
  f.track();
  f.advance(600);
  f.track('settings');
  f.advance(1);
  f.track();
  assert.deepEqual(f.events.filter(event => !event.open).map(event => event.dwellSec), [5, 1]);
});

for (const [file, view, end] of [
  ['client.js', 'settings', '\nappearance();'],
  ['quickpanel.js', 'quickpanel', '\nsystemTheme.addEventListener'],
]) {
  test(file + ' appearance applies same-view preference changes to the production tracker', () => {
    const f = fixture();
    const text = fs.readFileSync(path.join(frontend, file), 'utf8').replaceAll('\r\n', '\n');
    const start = text.indexOf('function appearance() {');
    const finish = text.indexOf(end, start);
    assert.ok(start >= 0 && finish > start, 'production appearance function must be available');
    const update = () => f.track(view);
    f.ctx.updateTelemetryView = update;
    const appearance = new Function('ctx', 'state', 'updateTelemetryView', 'document',
      'localStorage', 'systemTheme', '$', 'themeDropdown', 't', 'i18nMessages',
      text.slice(start, finish) + '\nreturn appearance;')(
      f.ctx, f.ctx, update,
      { documentElement: { dataset: {}, style: { setProperty() {} } }, body: { dataset: {} } },
      { getItem() { return null; } }, { matches: false },
      () => ({ setAttribute() {} }), null, value => value, {},
    );
    appearance();
    f.advance(1);
    f.ctx.desktop.preferences.telemetryEnabled = false;
    appearance();
    f.advance(600);
    f.ctx.desktop.preferences.telemetryEnabled = true;
    appearance();
    f.advance(2);
    f.track();
    assert.deepEqual(f.events.map(event => [event.name, event.open, event.dwellSec]),
      [[view, true, 0], [view, true, 0], [view, false, 2]]);
  });
}
