import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { homedir, tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { buildDevStackPlan } from './dev-stack.mjs';

const script = fileURLToPath(new URL('./dev-stack.mjs', import.meta.url));

function fixture(t) {
  const root = mkdtempSync(path.join(tmpdir(), 'respire-dev-stack-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return { root, env: { HOME: path.join(root, 'home'), USERPROFILE: path.join(root, 'home'),
    RSRS_DATA_DIR: path.join(root, 'live') } };
}

test('default plan uses an isolated profile and explicit loopback Runtime arguments', t => {
  const { env } = fixture(t);
  const plan = buildDevStackPlan([], env);
  assert.equal(plan.port, 17169);
  assert.equal(plan.dataDir, path.join(tmpdir(), 'respire-dev-stack'));
  assert.equal(plan.processes.length, 1);
  assert.deepEqual(plan.processes[0].args, ['serve', '--foreground', '--host', '127.0.0.1',
    '--port', '17169', '--data-dir', plan.dataDir]);
  assert.equal(plan.builds[0].command, 'cargo');
  assert.ok(plan.builds[0].args.includes('--locked'));
});

test('custom options connect both applications to the same isolated profile', t => {
  const { root, env } = fixture(t);
  const dataDir = path.join(root, 'dev profile');
  const plan = buildDevStackPlan(['--dry-run', '--port', '17170', '--data-dir', dataDir, '--with-client2'], {
    ...env, RSRS_RPC_TOKEN: 'not-for-development', RSRS_SUPER: 'not-for-development',
    RSRS_INSTANCE_ID: 'live-override', PATH: 'kept',
  });
  assert.equal(plan.dryRun, true);
  assert.equal(plan.port, 17170);
  assert.equal(plan.builds.length, 2);
  assert.equal(plan.builds[1].command, 'go');
  assert.equal(plan.processes.length, 2);
  assert.equal(plan.env.RSRS_DATA_DIR, dataDir);
  assert.equal(plan.env.RSRS_RPC_PORT, '17170');
  assert.match(plan.env.RSRS_INSTANCE_ID, /^dev-\d+-[0-9a-f]{8}$/);
  assert.notEqual(plan.env.RSRS_INSTANCE_ID, 'live-override');
  assert.equal(plan.env.RSRS_RPC_TOKEN, undefined);
  assert.equal(plan.env.RSRS_SUPER, undefined);
  assert.equal(plan.env.PATH, 'kept');
  for (const key of ['HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME']) {
    assert.ok(plan.env[key].startsWith(dataDir + path.sep), key);
  }
  assert.equal(env.RSRS_DATA_DIR, path.join(root, 'live'));
});

test('instance IDs are deterministic and isolated by port and data directory', t => {
  const { root, env } = fixture(t);
  const dataDir = path.join(root, 'dev');
  const plan = buildDevStackPlan(['--port', '17170', '--data-dir', dataDir], env);
  const same = buildDevStackPlan(['--port', '17170', '--data-dir', dataDir], env);
  const otherPort = buildDevStackPlan(['--port', '17171', '--data-dir', dataDir], env);
  const otherDir = buildDevStackPlan(['--port', '17170', '--data-dir', path.join(root, 'other-dev')], env);
  assert.equal(plan.env.RSRS_INSTANCE_ID, same.env.RSRS_INSTANCE_ID);
  assert.notEqual(plan.env.RSRS_INSTANCE_ID, otherPort.env.RSRS_INSTANCE_ID);
  assert.notEqual(plan.env.RSRS_INSTANCE_ID, otherDir.env.RSRS_INSTANCE_ID);
});

test('rejects live and invalid ports, unknown flags, and missing values', t => {
  const { env } = fixture(t);
  for (const port of ['15169', '015169', '0', '-1', '65536', '1.5', '17169x', 'NaN', 'Infinity', ' ']) {
    assert.throws(() => buildDevStackPlan(['--port', port], env), /TCP port/);
  }
  for (const args of [['--unknown'], ['--port'], ['--data-dir'], ['--data-dir', '--dry-run']]) {
    assert.throws(() => buildDevStackPlan(args, env), /Unknown argument|requires a value/);
  }
  for (const port of ['1', '65535']) assert.equal(buildDevStackPlan(['--port', port], env).port, +port);
});

test('rejects live profile roots, descendants, and ancestors but permits siblings', t => {
  const { root, env } = fixture(t);
  for (const protectedPath of [path.join(env.HOME, '.rsrs'), env.RSRS_DATA_DIR]) {
    for (const dataDir of [protectedPath, path.join(protectedPath, 'child'), path.dirname(protectedPath)]) {
      assert.throws(() => buildDevStackPlan(['--data-dir', dataDir], env), /live profile/);
    }
  }
  assert.equal(buildDevStackPlan(['--data-dir', path.join(root, 'live-dev')], env).dataDir, path.join(root, 'live-dev'));
});

test('normalizes inherited live profile whitespace and home shortcuts', t => {
  const { root, env } = fixture(t);
  const home = homedir() || env.HOME || env.USERPROFILE;
  for (const [value, live] of [
    [' ~/library ', path.join(home, 'library')],
    [' ~\\library ', path.join(home, 'library')],
    [' ~ ', home],
    [' ~ ', path.resolve('~')],
    ['  ' + env.RSRS_DATA_DIR + '  ', env.RSRS_DATA_DIR],
  ]) {
    for (const dataDir of [live, path.join(live, 'child'), path.dirname(live)]) {
      assert.throws(() => buildDevStackPlan(['--data-dir', dataDir], {
        ...env, RSRS_DATA_DIR: value,
      }), /live profile/, value);
    }
  }
  const dataDir = path.join(root, 'dev');
  assert.equal(buildDevStackPlan(['--data-dir', dataDir], {
    ...env, RSRS_DATA_DIR: '   ',
  }).dataDir, dataDir);
});

test('rejects symlink or junction aliases of live profiles, including nonexistent descendants', t => {
  const { root, env } = fixture(t);
  mkdirSync(env.RSRS_DATA_DIR);
  const alias = path.join(root, 'alias');
  symlinkSync(env.RSRS_DATA_DIR, alias, process.platform === 'win32' ? 'junction' : 'dir');
  for (const dataDir of [alias, path.join(alias, 'new-profile')]) {
    assert.throws(() => buildDevStackPlan(['--data-dir', dataDir], env), /live profile/);
  }
  const reverseEnv = { ...env, RSRS_DATA_DIR: alias };
  assert.throws(() => buildDevStackPlan(['--data-dir', env.RSRS_DATA_DIR], reverseEnv), /live profile/);
});

test('CLI dry-run emits JSON without creating the profile or exposing inherited tokens', t => {
  const { root } = fixture(t);
  const dataDir = path.join(root, 'dry-run');
  const result = spawnSync(process.execPath, [script, '--dry-run', '--data-dir', dataDir, '--with-client2'], {
    encoding: 'utf8', env: { ...process.env, RSRS_RPC_TOKEN: 'private-test-token' },
  });
  assert.equal(result.status, 0, result.stderr);
  const output = JSON.parse(result.stdout);
  assert.equal(output.processes.length, 2);
  assert.match(output.env.RSRS_INSTANCE_ID, /^dev-17169-[0-9a-f]{8}$/);
  assert.equal(result.stdout.includes('private-test-token'), false);
  assert.equal(existsSync(dataDir), false);
  const refused = spawnSync(process.execPath, [script, '--dry-run', '--port', '15169'], { encoding: 'utf8' });
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /TCP port/);
});

async function freePort() {
  const server = createServer();
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const { port } = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

function supervisor(t, plan) {
  const wrapper = `import { runDevStack } from ${JSON.stringify(new URL('./dev-stack.mjs', import.meta.url).href)};
    process.on('message', signal => process.emit(signal));
    try { await runDevStack(JSON.parse(process.env.DEV_STACK_TEST_PLAN)); }
    finally { process.disconnect(); }`;
  const child = spawn(process.execPath, ['--input-type=module', '-e', wrapper], {
    env: { ...process.env, DEV_STACK_TEST_PLAN: JSON.stringify(plan) }, stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
  });
  let output = '';
  const pids = [];
  child.stdout.on('data', data => {
    output += data;
    for (const match of output.matchAll(/PID:(\d+)/g)) {
      if (!pids.includes(+match[1])) pids.push(+match[1]);
    }
  });
  child.stderr.on('data', data => { output += data; });
  const closed = new Promise((resolve, reject) => { child.once('error', reject); child.once('close', resolve); });
  t.after(() => {
    for (const pid of [...pids, child.pid]) {
      try { process.kill(pid); } catch (error) { if (error.code !== 'ESRCH') throw error; }
    }
  });
  return { child, closed, pids, output: () => output };
}

async function waitForOutput(run, text) {
  const deadline = Date.now() + 10000;
  while (!run.output().includes(text)) {
    assert.equal(run.child.exitCode, null, run.output());
    assert.ok(Date.now() < deadline, run.output());
    await new Promise(resolve => setTimeout(resolve, 20));
  }
}

for (const signal of ['SIGINT', 'SIGTERM']) {
  test(`${signal} joins owned Runtime and Client2 fixture processes`, { timeout: 15000 }, async t => {
    const { root, env } = fixture(t);
    const port = await freePort();
    const plan = buildDevStackPlan(['--port', String(port), '--data-dir', path.join(root, 'dev')], env);
    plan.builds = [];
    const runtime = `require('node:http').createServer((req,res)=>res.end('{}')).listen(${port}, '127.0.0.1');
      console.log('PID:'+process.pid);`;
    const client = `console.log('PID:'+process.pid); console.log('client-ready'); setInterval(()=>{},1000);`;
    plan.processes = [runtime, client].map(code => ({ command: process.execPath, args: ['-e', code], cwd: root }));
    const run = supervisor(t, plan);
    await waitForOutput(run, 'client-ready');
    run.child.send(signal);
    assert.equal(await run.closed, signal === 'SIGINT' ? 130 : 143, run.output());
    assert.equal(run.pids.length, 2);
    for (const pid of run.pids) assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' });
  });
}

test('build failure is propagated before Runtime starts', { timeout: 15000 }, async t => {
  const { root, env } = fixture(t);
  const plan = buildDevStackPlan(['--data-dir', path.join(root, 'dev')], env);
  plan.builds = [{ command: process.execPath, args: ['-e', 'process.exit(7)'], cwd: root }];
  plan.processes = [{ command: process.execPath, args: ['-e', "console.log('unexpected-runtime')"], cwd: root }];
  const run = supervisor(t, plan);
  assert.equal(await run.closed, 1);
  assert.match(run.output(), /exited with 7/);
  assert.equal(run.output().includes('unexpected-runtime'), false);
});

test('a failed Client2 launch stops the running Runtime', { timeout: 15000 }, async t => {
  const { root, env } = fixture(t);
  const port = await freePort();
  const plan = buildDevStackPlan(['--port', String(port), '--data-dir', path.join(root, 'dev')], env);
  plan.builds = [];
  plan.processes = [
    { command: process.execPath, args: ['-e', `require('node:http').createServer((req,res)=>res.end('{}'))
      .listen(${port},'127.0.0.1'); console.log('PID:'+process.pid);`], cwd: root },
    { command: path.join(root, 'missing-client'), args: [], cwd: root },
  ];
  const run = supervisor(t, plan);
  assert.equal(await run.closed, 1);
  assert.match(run.output(), /ENOENT/);
  assert.equal(run.pids.length, 1);
  assert.throws(() => process.kill(run.pids[0], 0), { code: 'ESRCH' });
});

test('cleanup completes after Runtime has already closed', { timeout: 15000 }, async t => {
  const { root, env } = fixture(t);
  const plan = buildDevStackPlan(['--port', String(await freePort()), '--data-dir', path.join(root, 'dev')], env);
  plan.builds = [];
  plan.processes = [{ command: process.execPath, args: ['-e', 'process.exit(0)'], cwd: root }];
  const run = supervisor(t, plan);
  assert.equal(await run.closed, 0, run.output());
});

test('cleanup terminates descendants after their build parent closes', {
  skip: process.platform === 'win32', timeout: 15000,
}, async t => {
  const { root, env } = fixture(t);
  const stopped = path.join(root, 'descendant-stopped');
  const descendant = "process.on('SIGTERM', () => { require('node:fs').writeFileSync(" +
    JSON.stringify(stopped) + ", 'stopped'); process.exit(0); }); setInterval(() => {}, 1000); process.send('ready');";
  const build = "const child = require('node:child_process').spawn(process.execPath, ['-e', " +
    JSON.stringify(descendant) + "], { stdio: ['ignore', 'ignore', 'ignore', 'ipc'] }); " +
    "child.once('message', () => { console.log('PID:' + child.pid); child.disconnect(); child.unref(); });";
  const plan = buildDevStackPlan(['--port', String(await freePort()), '--data-dir', path.join(root, 'dev')], env);
  plan.builds = [{ command: process.execPath, args: ['-e', build], cwd: root }];
  plan.processes = [{ command: process.execPath, args: ['-e', 'process.exit(0)'], cwd: root }];
  const run = supervisor(t, plan);
  assert.equal(await run.closed, 0, run.output());
  assert.equal(run.pids.length, 1, run.output());
  const deadline = Date.now() + 10000;
  while (!existsSync(stopped)) {
    assert.ok(Date.now() < deadline, 'descendant did not receive SIGTERM');
    await new Promise(resolve => setTimeout(resolve, 20));
  }
});
