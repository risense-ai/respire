import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {randomBytes} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {promisify} from 'node:util';
import {isolatedEnv, loopbackPort} from '../../targets.mjs';
const vectors = JSON.parse(await readFile(new URL('../crypto/vault-v1-v4.json', import.meta.url)));
const vault = vectors.vectors.find(v => v.version === 3 && v.domain === 'onememory');

async function device(root, binary, syncAccount, model) {
  const port = await loopbackPort();
  assert.notEqual(port, 15169);
  const token = randomBytes(32).toString('hex');
  const env = isolatedEnv(root, port, token);
  await mkdir(env.RSRS_DATA_DIR, {recursive: true});
  const {user, addr, token: sessionToken} = syncAccount;
  const {kdf_salt, urk_nonce, wrapped_urk, unlock_factor, secret_key} = vault;
  const session = {user, addr, token: sessionToken, vault_version: 3, kdf_salt, urk_nonce,
    wrapped_urk, pass: 'unused-synthetic', super: unlock_factor, secret_key};
  await writeFile(join(env.RSRS_DATA_DIR, 'session.json'), JSON.stringify(session), {flag: 'wx', mode: 0o600});
  Object.assign(env, {
    ONEMEMORY_DATA_DIR: env.RSRS_DATA_DIR, ONEMEMORY_RPC_PORT: String(port),
    ONEMEMORY_RPC_TOKEN: token, ONEMEMORY_NO_AUTOSYNC: '1',
    ONEMEMORY_MODEL_DIR: model, ONEMEMORY_M3_DIR: model
  });
  const options = {cwd: root, env, timeout: 30000, windowsHide: true};
  return async (...args) => {
    const {stdout} = await promisify(execFile)(binary, ['--direct', '--json', ...args], options);
    return JSON.parse(stdout);
  };
}

export async function legacyRoundTrip(binary, model, account, content) {
  const root = await mkdtemp(join(tmpdir(), 'rsrs-old-'));
  try {
    const a = await device(join(root, 'a'), binary, account, model);
    const b = await device(join(root, 'b'), binary, account, model);
    const create = async title => {
      const result = await a('remember', title === 'child' ? content : title, '--title', title, '--importance', 'important', '--force');
      return result.summary.id;
    };
    const original = await create('original');
    const parent = await create('parent');
    const child = await create('child');
    assert.equal(new Set([original, parent, child]).size, 3);
    await a('attach', child, '--parent', original);
    await a('sync');
    await b('sync');
    const initial = (await b('show', child)).details.entry;
    assert.equal(initial.content, content);
    assert.equal(initial.parent_id, original);
    await b('retitle', child, '--title', 'edited');
    await b('attach', child, '--parent', parent);
    await b('sync');
    await a('sync');
    const {entry} = (await a('show', child)).details;
    assert.equal(entry.title, 'edited');
    assert.equal(entry.parent_id, parent);
    assert.equal(entry.content, content);
    await a('forget', child);
    await a('sync');
    await b('sync');
    await assert.rejects(b('show', child), error => {
      const reply = JSON.parse(error.stdout);
      return error.code === 1 && reply.command === 'show' && reply.status === 'fail' &&
        reply.summary.id === child && reply.items.some(item => item.name === 'entry' && item.value === 'not found');
    });
  } finally {
    await rm(root, {recursive: true});
  }
}
