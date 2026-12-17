import assert from 'node:assert/strict';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {cliTarget} from '../../test-cases/cli-e2e/command.mjs';
import {assertBinary, withCleanup} from '../../test-cases/targets.mjs';

export async function verifyCliInject(cliBinary) {
  await assertBinary(cliBinary, 'CLI');
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'respire-cli-inject-')));
  await withCleanup(async () => {
    const home = join(root, 'home');
    const project = join(root, 'synthetic checkout');
    const data = join(root, 'local-runtime-data');
    const codexHome = join(home, '.codex');
    const env = {};
    for (const key of ['SystemRoot', 'WINDIR', 'PATH', 'PATHEXT', 'SYSTEMDRIVE']) {
      if (process.env[key]) env[key] = process.env[key];
    }
    Object.assign(env, {
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(home, '.config'),
      XDG_DATA_HOME: join(home, '.local', 'share'),
      XDG_CACHE_HOME: join(home, '.cache'),
      CODEX_HOME: codexHome,
      TEMP: join(root, 'tmp'),
      TMP: join(root, 'tmp'),
      TMPDIR: join(root, 'tmp'),
      RSRS_NO_AUTOSYNC: '1',
      RSRS_NO_AUTOSTART: '1',
      RSRS_DATA_DIR: data,
    });
    for (const dir of [home, project, data, env.APPDATA, env.LOCALAPPDATA, codexHome, env.TEMP]) {
      mkdirSync(dir, {recursive: true});
    }

    const config = join(codexHome, 'AGENTS.md');
    const original = Buffer.from('# Synthetic Codex fixture\n\nKeep this preexisting user text.\n');
    const projectControl = join(project, 'AGENTS.md');
    writeFileSync(config, original, {flag: 'wx'});
    writeFileSync(projectControl, 'synthetic project remains untouched\n', {flag: 'wx'});

    const files = () => readdirSync(root, {recursive: true}).sort();
    const before = files();
    const target = cliTarget(cliBinary, {target: {}, env, root: project});
    const invoke = async (...args) => {
      const {exit, data: envelope} = await target.cli({
        args: ['--json', 'inject', '--id', 'codex', ...args],
        format: 'json',
      });
      assert.equal(exit, 0);
      assert.equal(envelope.command, 'inject');
      assert.equal(envelope.status, 'ok');
      assert.deepEqual(envelope.errors, []);
      return envelope.summary.changed;
    };

    assert.equal(await invoke(), true, 'Initial inject should modify AGENTS.md');
    const written = readFileSync(config);
    const document = written.toString('utf8');
    assert.ok(document.startsWith(original.toString('utf8')));
    assert.equal((document.match(/<!-- respire:begin -->/g) ?? []).length, 1);
    assert.equal((document.match(/<!-- respire:end -->/g) ?? []).length, 1);
    assert.ok(document.includes('Respire Runtime MCP'), 'Injected block must reference Respire Runtime MCP');

    assert.equal(await invoke(), false, 'Second inject must be idempotent');
    assert.deepEqual(readFileSync(config), written);

    assert.equal(await invoke('--remove'), true, 'Remove should strip injected block');
    const removed = readFileSync(config);
    assert.ok(
      removed.equals(original) || removed.equals(Buffer.concat([original, Buffer.from('\n\n')])),
      'Removed config must preserve preexisting user text',
    );

    assert.equal(await invoke('--remove'), false, 'Second remove must be idempotent');
    assert.deepEqual(readFileSync(config), removed);
    assert.equal(readFileSync(projectControl, 'utf8'), 'synthetic project remains untouched\n');
    assert.equal(existsSync(join(data, 'runtime', 'endpoint.json')), false);
    assert.deepEqual(files(), before);

    // Verify --targets, dsh (cover), workbuddy (ref-block), --all --id conflict, and malformed markers.
    const targetsRes = await target.cli({args: ['--json', 'inject', '--targets'], format: 'json'});
    assert.equal(targetsRes.exit, 0);
    assert.equal(targetsRes.data?.status, 'ok');
    assert.ok(Array.isArray(targetsRes.data?.details));

    const conflictRes = await target.cli({args: ['--json', 'inject', '--all', '--id', 'codex'], format: 'json'});
    assert.notEqual(conflictRes.exit, 0);

    mkdirSync(join(home, '.dsh'), {recursive: true});
    const dshRes = await target.cli({args: ['--json', 'inject', '--id', 'dsh'], format: 'json'});
    assert.equal(dshRes.exit, 0);
    assert.equal(dshRes.data?.summary?.changed, true);
    assert.ok(existsSync(join(home, '.dsh', 'AGENTS.md')));

    // On Windows dirs::data_local_dir() uses Known Folders and ignores LOCALAPPDATA overrides.
    if (process.platform !== 'win32') {
      mkdirSync(join(home, '.workbuddy'), {recursive: true});
      const wbRes = await target.cli({args: ['--json', 'inject', '--id', 'workbuddy'], format: 'json'});
      assert.equal(wbRes.exit, 0);
      assert.equal(wbRes.data?.summary?.changed, true);
      assert.ok(existsSync(join(home, '.workbuddy', 'MEMORY.md')));
    }

    const removeAllRes = await target.cli({args: ['--json', 'inject', '--remove'], format: 'json'});
    assert.equal(removeAllRes.exit, 0);
    assert.equal(existsSync(join(home, '.dsh', 'AGENTS.md')), false);

    writeFileSync(config, '<!-- respire:begin -->\nunclosed marker\n');
    const malformedRes = await target.cli({args: ['--json', 'inject', '--id', 'codex'], format: 'json'});
    assert.notEqual(malformedRes.exit, 0);
  }, async () => {
    rmSync(root, {recursive: true, force: true});
  });
}
