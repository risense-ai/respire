// Frozen writer qualification. Start a disposable respire-server and PostgreSQL first.
import assert from 'node:assert/strict';
import {appendFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {parseArgs} from 'node:util';
import {randomBytes, randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {setTimeout as delay} from 'node:timers/promises';
import {withRuntime} from '../../targets.mjs';
import {legacyRoundTrip} from './sync-monolith.mjs';

import {migratedDevice} from './preview-device.mjs';
import {historicalPrivacyRecord, privacyRecord} from './preview-privacy.mjs';
import {checkPrivacyEgress, checkPrivacySql} from './preview-privacy-source.mjs';
import {mixedOldRewrite} from './rich-rewrite-407.mjs';

const [, , binary, port, ...args] = process.argv;
const {values: {preview, capture, 'privacy-fields': privacyFields, 'privacy-cli': privacyCli, 'rich-rewrites': richRewrites}, positionals} = parseArgs({
  args, allowPositionals: true,
  options: {preview: {type: 'string'}, capture: {type: 'string'}, 'privacy-fields': {type: 'boolean'}, 'privacy-cli': {type: 'string'}, 'rich-rewrites': {type: 'boolean'}}
});
assert(!privacyFields || (preview && capture && privacyCli), '--privacy-fields requires --preview, --privacy-cli and a fresh --capture');
assert(!richRewrites || (preview && capture && privacyCli), '--rich-rewrites requires --preview, --privacy-cli and a fresh --capture');
assert(positionals.length <= 1, 'Supply at most one legacy model path');
const [model] = positionals;
assert(Number.isInteger(+port) && +port > 1023 && +port <= 65535, 'Supply Runtime path and disposable server port');
const origin = 'http://127.0.0.1:' + Number(port);
const health = await (await fetch(origin + '/health', {redirect: 'error'})).json();
assert.equal(health.source_revision, 'fb370b2a49193db64d2530c9af9a2a3895fd231c');

const markers = [];
if (capture) {
  mkdirSync(capture);
  for (const name of ['http', 'logs']) mkdirSync(join(capture, name));
}

async function sync(target) {
  const accepted = await target.request({method: 'POST', path: '/v1/sync/trigger', body: {}});
  assert.equal(accepted.status, 202);
  const path = '/v1/operations/' + accepted.data.operation_id;
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const {status, data} = await target.request({method: 'GET', path});
    assert.equal(status, 200);
    if (data.state === 'completed') return;
    assert(['pending', 'running'].includes(data.state), 'Sync ' + JSON.stringify(data));
    await delay(100);
  }
  assert.fail('Sync timed out');
}

async function roundTrip(a, b, content) {
  await sync(a);
  const create = async title => {
    const result = await a.request({method: 'POST', path: '/v1/memories', body: {title, content: title + content, importance: 'trivial'}});
    assert.equal(result.status, 201);
    return result.data.id;
  };
  const parent = await create('parent');
  const path = '/v1/memories/' + await create('child');
  await sync(a);
  await sync(b);
  const get = {method: 'GET', path};
  assert.equal((await b.request(get)).data.content, 'child' + content);
  const edited = await b.request({method: 'PATCH', path, body: {title: 'edited', parent_id: parent}});
  assert.equal(edited.status, 200);
  await sync(b);
  await sync(a);
  const {data} = await a.request(get);
  assert.equal(data.title, 'edited');
  assert.equal(data.parent_id, parent);
  assert.equal(data.content, 'child' + content);
  assert.equal((await a.request({method: 'DELETE', path})).status, 204);
  await sync(a);
  await sync(b);
  assert.equal((await b.request(get)).status, 404);
}

// Only emulate absent endpoints. The unmodified server owns all successful responses.
for (const push of ['/v2/push/batch', '/push/batch', '/push']) {
  const privacySources = [];
  const user = 'writer-' + randomUUID();
  const registration = await fetch(origin + '/register', {
    method: 'POST', redirect: 'error', headers: {'content-type': 'application/json'},
    body: JSON.stringify({user, pass_hash: randomBytes(32).toString('hex')})
  });
  assert.equal(registration.status, 200);
  const {token} = await registration.json();
  assert(token);
  const marker = randomUUID();
  markers.push(marker);
  const paths = new Set();
  let failure;
  const proxy = createServer(async (req, res) => {
    try {
      const route = req.url.split('?')[0];
      const bytes = await buffer(req);
      if (capture) {
        const request = {
          method: req.method, path: req.url, type: req.headers['content-type'],
          encoding: req.headers['content-encoding'] ?? 'identity', body_base64: bytes.toString('base64')
        };
        appendFileSync(join(capture, 'http', 'sync.jsonl'), JSON.stringify(request) + '\n');
      }
      for (const value of markers) {
        assert(!bytes.includes(value), 'Plaintext field reached sync');
      }
      if (privacySources.length && ['/v2/push/batch', '/push/batch', '/push'].includes(route)) {
        checkPrivacyEgress(route, JSON.parse(bytes.toString('utf8')), privacySources);
      }
      if ((route === '/sync/capabilities' && push !== '/v2/push/batch') ||
          (route === '/push/batch' && push === '/push')) {
        res.writeHead(404).end('{}');
        return;
      }
      const reply = await fetch(origin + req.url, {
        method: req.method, redirect: 'error', body: bytes.length ? bytes : undefined,
        headers: {authorization: req.headers.authorization, 'content-type': 'application/json'}
      });
      if (reply.ok) paths.add(route);
      res.writeHead(reply.status, {'content-type': 'application/json'}).end(Buffer.from(await reply.arrayBuffer()));
    } catch (error) {
      failure = error;
      res.writeHead(500).end('{}');
    }
  });
  proxy.listen(0, '127.0.0.1');
  await once(proxy, 'listening');
  try {
    const syncAccount = {user, token, urk: randomBytes(32), addr: 'http://127.0.0.1:' + proxy.address().port};
    const device = run => withRuntime(binary, {syntheticReady: true}, run, {syncAccount});
    try {
      const exercise = (a, b) => roundTrip(a, b, 'x'.repeat(501) + marker);
      const baseline = () => model
        ? legacyRoundTrip(binary, model, syncAccount, 'x'.repeat(501) + marker)
        : device(a => device(b => exercise(a.target, b.target)));
      await baseline();
      if (preview) {
        await migratedDevice(binary, preview, syncAccount, marker, async (candidate, checkPending) => {
          const checkPrivacy = await privacyRecord(candidate, markers);
          await device(async old => {
            await sync(candidate);
            await sync(old.target);
            await checkPending(old.target);
            await checkPrivacy(old.target);
            await exercise(old.target, candidate);
            await exercise(candidate, old.target);
            await checkPrivacy(candidate);
          });
        }, capture);
        await baseline();
        console.log('PASS', push, 'old-only before/after and mixed directions');
        if (privacyFields) {
          const options = {markers, cli: privacyCli, mode: 'controlled_writers', kind: 'known', participants: []};
          const a = await migratedDevice(binary, preview, syncAccount, marker, async (candidate, check, source) => {
            privacySources.push(source);
            await historicalPrivacyRecord(candidate, source);
            const b = await migratedDevice(binary, preview, syncAccount, marker, async (receiver, checkOther, other) => {
              privacySources.push(other);
              await historicalPrivacyRecord(receiver, other);
              await sync(candidate);
              await sync(receiver);
              await historicalPrivacyRecord(receiver, source);
              checkPrivacySql(other.databasePath, source, true, {received: true});
              await sync(candidate);
              await historicalPrivacyRecord(candidate, other);
              checkPrivacySql(source.databasePath, other, true, {received: true});
              for (const item of [source, other]) {
                assert.equal(item.receipt.actual_extended_transport, push);
                item.receipt.client_recovery = 'VERIFIED_FULL_SQL';
                item.receipt.sync_completed = true;
              }
              await check(candidate);
              await checkOther(receiver);
            }, capture, options);
            writeFileSync(join(capture, 'privacy-receipt-' + b.id + '.json'), JSON.stringify(b, null, 2) + '\n', {flag: 'wx'});
          }, capture, options);
          writeFileSync(join(capture, 'privacy-receipt-' + a.id + '.json'), JSON.stringify(a, null, 2) + '\n', {flag: 'wx'});
          const unknown = await migratedDevice(binary, preview, syncAccount, marker,
            async (target, check, source) => {
              await check(target);
              await historicalPrivacyRecord(target, source);
              await check(target);
              source.receipt.basic_read_control = 'HTTP 200 before and after the rich read';
            },
            capture, {markers, kind: 'unknown', cli: privacyCli, mode: 'isolated'});
          writeFileSync(join(capture, 'privacy-receipt-' + unknown.id + '.json'), JSON.stringify(unknown, null, 2) + '\n', {flag: 'wx'});
        }
        if (richRewrites) for (const kind of ['known', 'unknown']) {
          const receipt = await mixedOldRewrite(binary, preview, syncAccount, privacyCli, kind, capture, sync);
          writeFileSync(join(capture, 'rich-rewrite-' + push.replaceAll('/', '-') + '-' + kind + '.json'),
            JSON.stringify(receipt, null, 2) + '\n', {flag: 'wx'});
        }
        if (richRewrites) {
          await baseline();
          console.log('PASS', push, 'separate old-only service after rich rewrite attempts');
        }
      }
    } catch (error) {
      throw failure ?? error;
    }
    if (failure) throw failure;
    assert.deepEqual([...paths].filter(path => path.endsWith('/push') || path.endsWith('/push/batch')), [push]);
    console.log('PASS', push, 'create, read, edit, reparent, delete, body marker absent');
  } finally {
    await new Promise(resolve => proxy.close(resolve));
  }
}

if (capture) writeFileSync(join(capture, 'markers.json'), JSON.stringify(markers));
