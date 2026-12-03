#!/usr/bin/env node
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, realpathSync } from 'node:fs';
import { createServer } from 'node:net';
import { homedir, tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));

function canonicalPath(value) {
  const absolute = path.resolve(value);
  try {
    return realpathSync.native(absolute);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return path.join(canonicalPath(path.dirname(absolute)), path.basename(absolute));
  }
}

function overlaps(left, right) {
  if (process.platform === 'win32') [left, right] = [left.toLowerCase(), right.toLowerCase()];
  const inside = (a, b) => {
    const relative = path.relative(a, b);
    return relative === '' || (!relative.startsWith(`..${path.sep}`) && relative !== '..' && !path.isAbsolute(relative));
  };
  return inside(left, right) || inside(right, left);
}

export function buildDevStackPlan(args = [], env = process.env) {
  let port = '17169';
  let dataDir = path.join(tmpdir(), 'respire-dev-stack');
  let dryRun = false;
  let withClient2 = false;
  for (let index = 0; index < args.length; index++) {
    const arg = args[index];
    if (arg === '--dry-run') dryRun = true;
    else if (arg === '--with-client2') withClient2 = true;
    else if (arg === '--port' || arg === '--data-dir') {
      const value = args[++index];
      if (!value || value.startsWith('--')) throw new Error(`${arg} requires a value`);
      if (arg === '--port') port = value;
      else dataDir = value;
    } else throw new Error(`Unknown argument: ${arg}`);
  }
  if (!/^\d+$/.test(port) || +port < 1 || +port > 65535 || +port === 15169) {
    throw new Error('Use a TCP port from 1 to 65535 other than live port 15169');
  }
  dataDir = path.resolve(dataDir);
  const protectedPaths = [homedir(), env.HOME, env.USERPROFILE].filter(Boolean).map(home => path.join(home, '.rsrs'));
  let liveDataDir = env.RSRS_DATA_DIR?.trim();
  if (liveDataDir) protectedPaths.push(liveDataDir);
  if (liveDataDir === '~' || /^~[/\\]/.test(liveDataDir)) {
    liveDataDir = path.join(homedir() || env.HOME || env.USERPROFILE, liveDataDir.slice(2));
  }
  if (liveDataDir) protectedPaths.push(liveDataDir);
  for (const protectedPath of protectedPaths) {
    if (overlaps(dataDir, path.resolve(protectedPath)) || overlaps(canonicalPath(dataDir), canonicalPath(protectedPath))) {
      throw new Error('Development data directory overlaps a live profile');
    }
  }
  const childEnv = Object.fromEntries(Object.entries(env).filter(([key]) => !/^RSRS_/i.test(key)));
  Object.assign(childEnv, {
    RSRS_DATA_DIR: dataDir, RSRS_RPC_PORT: String(+port),
    RSRS_INSTANCE_ID: `dev-${+port}-${createHash('sha256').update(dataDir).digest('hex').slice(0, 8)}`,
    HOME: path.join(dataDir, 'home'), USERPROFILE: path.join(dataDir, 'home'),
    APPDATA: path.join(dataDir, 'appdata'), LOCALAPPDATA: path.join(dataDir, 'localappdata'),
    XDG_CONFIG_HOME: path.join(dataDir, 'config'), XDG_DATA_HOME: path.join(dataDir, 'data'),
    XDG_CACHE_HOME: path.join(dataDir, 'cache'),
  });
  const target = path.resolve(env.CARGO_TARGET_DIR || path.join(root, 'apps/runtime/target'));
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const runtime = path.join(target, 'debug', `rsrs-runtime${suffix}`);
  const client = path.join(dataDir, 'bin', `respire-client2${suffix}`);
  const builds = [{ command: 'cargo', args: ['build', '--locked', '--manifest-path', 'apps/runtime/Cargo.toml',
    '-p', 'respire_runtime', '--bin', 'rsrs-runtime', '--target-dir', target], cwd: root }];
  const processes = [{ command: runtime, args: ['serve', '--foreground', '--host', '127.0.0.1',
    '--port', String(+port), '--data-dir', dataDir], cwd: root }];
  if (withClient2) {
    builds.push({ command: 'go', args: ['build', '-tags', process.platform === 'linux' ? 'production,gtk3' : 'production',
      '-o', client, '.'], cwd: path.join(root, 'apps/client2') });
    processes.push({ command: client, args: [], cwd: path.join(root, 'apps/client2') });
  }
  return { dryRun, port: +port, dataDir, env: childEnv, builds, processes };
}

export async function runDevStack(plan) {
  const children = new Set();
  const controller = new AbortController();
  let signalCode;
  const onInt = () => { signalCode = 130; controller.abort(); };
  const onTerm = () => { signalCode = 143; controller.abort(); };
  process.on('SIGINT', onInt);
  process.on('SIGTERM', onTerm);
  const start = (command, env) => {
    controller.signal.throwIfAborted();
    const child = spawn(command.command, command.args, {
      cwd: command.cwd, env, stdio: 'inherit', detached: process.platform !== 'win32', windowsHide: true,
    });
    const entry = { child, exited: false };
    children.add(entry);
    const done = new Promise((resolve, reject) => {
      child.once('error', reject);
      child.once('close', (code, signal) => {
        entry.exited = true;
        if (code === 0) resolve();
        else reject(new Error(`${command.command} exited with ${signal || code}`));
      });
    });
    done.catch(() => {}); // The owner awaits this promise after startup or during cleanup.
    return { child, done };
  };
  const interrupted = new Promise((_, reject) => {
    controller.signal.addEventListener('abort', () => reject(controller.signal.reason), { once: true });
  });
  interrupted.catch(() => {});
  try {
    for (const key of ['HOME', 'APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME']) {
      mkdirSync(plan.env[key], { recursive: true, mode: 0o700 });
    }
    mkdirSync(path.join(plan.dataDir, 'bin'), { recursive: true, mode: 0o700 });
    for (const build of plan.builds) await Promise.race([start(build, process.env).done, interrupted]);
    await new Promise((resolve, reject) => {
      const server = createServer();
      server.once('error', reject);
      server.listen(plan.port, '127.0.0.1', () => server.close(resolve));
    });
    const runtime = start(plan.processes[0], plan.env);
    if (plan.processes.length > 1) {
      await Promise.race([runtime.done.then(() => { throw new Error('Runtime exited before Client2 startup'); }),
        interrupted, waitForRuntime(plan, controller.signal)]);
    }
    const running = [runtime.done];
    if (plan.processes.length > 1) running.push(start(plan.processes[1], plan.env).done);
    await Promise.race([...running, interrupted]);
  } catch (error) {
    if (!signalCode) throw error;
  } finally {
    controller.abort();
    await Promise.all([...children].map(async entry => {
      const { child } = entry;
      if (!child.pid) return;
      const closed = entry.exited ? null : new Promise(resolve => child.once('close', resolve));
      if (process.platform === 'win32') {
        if (entry.exited) return;
        await new Promise((resolve, reject) => {
          const killer = spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true });
          killer.once('error', reject);
          killer.once('close', code => code === 0 || child.exitCode !== null ? resolve() : reject(new Error(`taskkill exited with ${code}`)));
        });
      } else {
        try { process.kill(-child.pid, 'SIGTERM'); } catch (error) { if (error.code !== 'ESRCH') throw error; }
      }
      if (!entry.exited) await closed;
    }));
    process.off('SIGINT', onInt);
    process.off('SIGTERM', onTerm);
  }
  if (signalCode) process.exitCode = signalCode;
}

async function waitForRuntime(plan, signal) {
  for (;;) {
    signal.throwIfAborted();
    try {
      const response = await fetch(`http://127.0.0.1:${plan.port}/v1/health`, { signal, redirect: 'error' });
      if (!response.ok) throw new Error(`Runtime health returned HTTP ${response.status}`);
      await response.body?.cancel();
      return;
    } catch (error) {
      if (error.cause?.code !== 'ECONNREFUSED') throw error;
    }
    await new Promise(resolve => setTimeout(resolve, 100));
  }
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) {
  try {
    const plan = buildDevStackPlan(process.argv.slice(2));
    if (plan.dryRun) console.log(JSON.stringify({ ...plan, env: {
      RSRS_DATA_DIR: plan.env.RSRS_DATA_DIR, RSRS_RPC_PORT: plan.env.RSRS_RPC_PORT, HOME: plan.env.HOME,
      RSRS_INSTANCE_ID: plan.env.RSRS_INSTANCE_ID,
    } }, null, 2));
    else await runDevStack(plan);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
