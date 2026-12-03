#!/usr/bin/env node
// Prepare generated SDK code without installing tools or changing host settings.
import { spawnSync } from 'node:child_process';
import { existsSync, statSync } from 'node:fs';
import path from 'node:path';

const root = process.cwd();
function run(command, args) {
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.join(' ')} failed (${result.status ?? result.signal}).`);
}

try {
  for (const file of ['AGENTS.md', 'apps/runtime/Cargo.toml']) {
    if (!existsSync(path.join(root, file))) throw new Error('Run setup from the Respire repository root.');
  }
  run(process.execPath, ['--version']);
  run('cargo', ['--version']);
  run('go', ['version']);
  const fixtures = path.join(root, 'apps/cli/test-support/runtime-control');
  if (!existsSync(fixtures) || !statSync(fixtures).isDirectory()) {
    throw new Error('Missing vendored CLI fixtures: apps/cli/test-support/runtime-control');
  }
  run('go', ['-C', 'packages/runtime-sdk-go', 'generate', './...']);
  console.log('Setup complete. Run make check for repository checks.');
} catch (error) {
  console.error(`Setup failed: ${error.message}`);
  process.exitCode = 1;
}
