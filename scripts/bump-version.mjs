import fs from 'node:fs';
import { randomUUID } from 'node:crypto';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const semver = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-dev\.(0|[1-9][0-9]*))?$/;
const components = {
  runtime: ['apps/runtime/runtime/Cargo.toml', 'apps/runtime/Cargo.lock'],
  cli: ['apps/cli/cli/Cargo.toml', 'apps/cli/Cargo.lock', 'apps/cli/npm/artifact-manifest.json'],
  client2: ['apps/client2/main.go'],
};

function replaceVersion(text, pattern, version, label) {
  const matches = [...text.matchAll(pattern)];
  if (matches.length !== 1 || !semver.test(matches[0][2]) || matches[0][2].includes('\n')) {
    throw new Error(`${label}: expected exactly one valid version marker`);
  }
  return text.replace(pattern, (_, before, old, after) => before + version + after);
}

function tomlVersion(text, name, lock, version, label) {
  const sections = [...text.matchAll(/^(?:\uFEFF)?\[([^\r\n]+)\][ \t]*\r?\n([\s\S]*?)(?=^\[|(?![\s\S]))/gm)];
  const matches = sections.filter(section => section[1] === (lock ? '[package]' : 'package') &&
    (!lock || new RegExp(`^name[ \\t]*=[ \\t]*"${name}"[ \\t]*\\r?$`, 'm').test(section[2])));
  if (matches.length !== 1) throw new Error(`${label}: expected exactly one ${name} package section`);
  const section = matches[0];
  const updated = replaceVersion(section[0], /^(version[ \t]*=[ \t]*")([^"\r\n]+)("[ \t]*(?:#[^\r\n]*)?\r?)$/gm, version, label);
  return text.slice(0, section.index) + updated + text.slice(section.index + section[0].length);
}

function jsonVersion(text, version, label) {
  const data = JSON.parse(text.replace(/^\uFEFF/, ''));
  if (typeof data.cliVersion !== 'string' || !semver.test(data.cliVersion)) {
    throw new Error(`${label}: missing or invalid cliVersion`);
  }
  const tokens = [...text.matchAll(/"(?:\\.|[^"\\])*"|[{}\[\]:,]/g)];
  const values = [];
  let depth = 0;
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i][0];
    if (token === '{' || token === '[') depth++;
    else if (token === '}' || token === ']') depth--;
    else if (depth === 1 && token.startsWith('"') && ['{', ','].includes(tokens[i - 1]?.[0]) &&
      JSON.parse(token) === 'cliVersion') values.push(tokens[i + 2]);
  }
  if (values.length !== 1 || !values[0] || JSON.parse(values[0][0]) !== data.cliVersion) {
    throw new Error(`${label}: expected exactly one top-level cliVersion marker`);
  }
  const value = values[0];
  return text.slice(0, value.index) + JSON.stringify(version) + text.slice(value.index + value[0].length);
}

export function bumpComponentVersion({ root, component, version, dryRun = false }) {
  if (!Object.hasOwn(components, component)) throw new Error('Component must be runtime, cli, or client2');
  if (typeof version !== 'string' || !semver.test(version) || /[\r\n]/.test(version)) {
    throw new Error('Version must be stable or dev SemVer without leading zeros');
  }
  const changes = components[component].map(relative => {
    const file = resolve(root, relative);
    const stat = fs.lstatSync(file);
    if (!stat.isFile()) throw new Error(`${relative}: expected a regular file`);
    const original = fs.readFileSync(file);
    const text = original.toString('utf8');
    if (!Buffer.from(text, 'utf8').equals(original)) throw new Error(`${relative}: invalid UTF-8`);
    let updated;
    if (relative.endsWith('.toml') || relative.endsWith('.lock')) {
      updated = tomlVersion(text, component === 'runtime' ? 'respire_runtime' : 'respire',
        relative.endsWith('.lock'), version, relative);
    } else if (relative.endsWith('.json')) {
      updated = jsonVersion(text, version, relative);
    } else {
      updated = replaceVersion(text, /^(var version = ")([^"\r\n]+)("\r?)$/gm, version, relative);
    }
    return { file, relative, original, updated, mode: stat.mode };
  });
  const pending = changes.filter(change => !change.original.equals(Buffer.from(change.updated)));
  if (!dryRun && pending.length) {
    const staged = [];
    const failures = [];
    try {
      for (const change of pending) {
        const suffix = `.bump-${randomUUID()}`;
        const entry = { ...change, temp: change.file + suffix, backup: change.file + suffix + '.bak', committed: false };
        staged.push(entry);
        fs.writeFileSync(entry.temp, change.updated, { flag: 'wx', mode: change.mode });
        fs.writeFileSync(entry.backup, change.original, { flag: 'wx', mode: change.mode });
      }
      for (const entry of staged) {
        fs.renameSync(entry.temp, entry.file);
        entry.committed = true;
      }
    } catch (error) {
      failures.push(error);
      for (const entry of staged.toReversed()) {
        if (!entry.committed) continue;
        try {
          fs.renameSync(entry.backup, entry.file);
          entry.committed = false;
        } catch (rollbackError) {
          entry.preserveBackup = true;
          failures.push(new Error(`Rollback failed; original retained at ${entry.backup}`, { cause: rollbackError }));
        }
      }
    } finally {
      for (const entry of staged) {
        for (const path of [entry.temp, ...(entry.preserveBackup ? [] : [entry.backup])]) {
          try {
            fs.rmSync(path, { force: true });
          } catch (error) {
            failures.push(new Error(`Cleanup failed for ${path}`, { cause: error }));
          }
        }
      }
    }
    if (failures.length > 1) throw new AggregateError(failures, failures.map(item => item.message).join('; '));
    if (failures.length) throw failures[0];
  }
  return { component, version, dryRun, files: pending.map(change => change.relative) };
}

function main(args) {
  const [component, version, ...options] = args;
  let root = process.cwd();
  let dryRun = false;
  let hasRoot = false;
  for (let i = 0; i < options.length; i++) {
    if (options[i] === '--dry-run' && !dryRun) dryRun = true;
    else if (options[i] === '--root' && !hasRoot && options[i + 1] && !options[i + 1].startsWith('--')) {
      root = resolve(options[++i]);
      hasRoot = true;
    } else throw new Error('Usage: node scripts/bump-version.mjs <runtime|cli|client2> <version> [--dry-run] [--root <dir>]');
  }
  console.log(JSON.stringify(bumpComponentVersion({ root, component, version, dryRun })));
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
