// Frozen writer qualification. Start a disposable respire-server and PostgreSQL first.
import assert from 'node:assert/strict';
import {appendFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {parseArgs} from 'node:util';
import {randomBytes, randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:http';
import {buffer} from 'node:stream/consumers';
import {withRuntime} from '../../targets.mjs';
import {legacyRoundTrip} from './sync-monolith.mjs';

import {migratedDevice} from './preview-device.mjs';
import {historicalPrivacyRecord, privacyRecord} from './preview-privacy.mjs';
import {checkPrivacyEgress, checkPrivacySql} from './preview-privacy-source.mjs';
import {mixedOldRewrite} from './rich-rewrite-407.mjs';
import {probeUnknownRewrite, syncTerminal} from './rich-unknown-407.mjs';
import {collectGatePair, responseEvidence, sameAccountGate} from './rich-same-account-407.mjs';

const [, , binary, port, ...args] = process.argv;
const {values: {preview, capture, 'privacy-fields': privacyFields, 'privacy-cli': privacyCli, 'rich-rewrites': richRewrites, 'rich-cohort': richCohort}, positionals} = parseArgs({
  args, allowPositionals: true,
  options: {preview: {type: 'string'}, capture: {type: 'string'}, 'privacy-fields': {type: 'boolean'}, 'privacy-cli': {type: 'string'}, 'rich-rewrites': {type: 'boolean'}, 'rich-cohort': {type: 'string'}}
});
assert(!privacyFields || (preview && capture && privacyCli), '--privacy-fields requires --preview, --privacy-cli and a fresh --capture');
assert(!richRewrites || (preview && capture && privacyCli), '--rich-rewrites requires --preview, --privacy-cli and a fresh --capture');
assert(!richCohort || (richRewrites && ['known', 'unknown-old-to-new', 'unknown-new-to-old', 'same-account-gate', 'same-account-enabled'].includes(richCohort)),
  '--rich-cohort requires --rich-rewrites and a named cohort');
assert(positionals.length <= 1, 'Supply at most one legacy model path');
const [model] = positionals;
assert(Number.isInteger(+port) && +port > 1023 && +port <= 65535, 'Supply Runtime path and disposable server port');
const origin = 'http://127.0.0.1:' + Number(port);
const sameAccountCohort = ['same-account-gate', 'same-account-enabled'].includes(richCohort);
const health = await (await fetch(origin + '/health', {redirect: 'error'})).json();
assert.equal(health.source_revision, 'fb370b2a49193db64d2530c9af9a2a3895fd231c');

const markers = [];
const richFailures = [];
const gateResults = [];
if (capture) {
  mkdirSync(capture);
  for (const name of ['http', 'logs']) mkdirSync(join(capture, name));
}

async function sync(target) {
  const result = await syncTerminal(target);
  if (result.state !== 'completed') {
    const status = await target.request({method: 'GET', path: '/v1/sync/status'});
    if (capture) appendFileSync(join(capture, 'sync-failures.jsonl'), JSON.stringify({result, status}) + '\n');
  }
  assert.equal(result.state, 'completed', 'Sync ' + JSON.stringify(result));
}

async function register() {
  const user = 'writer-' + randomUUID();
  const registration = await fetch(origin + '/register', {
    method: 'POST', redirect: 'error', headers: {'content-type': 'application/json'},
    body: JSON.stringify({user, pass_hash: randomBytes(32).toString('hex')})
  });
  assert.equal(registration.status, 200);
  const {token} = await registration.json();
  assert(token);
  return {user, token};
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
for (const cohort of richRewrites ? richCohort ? [richCohort] : ['known', 'unknown-old-to-new', 'unknown-new-to-old'] : [undefined])
for (const push of ['/v2/push/batch', '/push/batch', '/push']) {
  const privacySources = [];
  const {user, token} = await register();
  const marker = randomUUID();
  markers.push(marker);
  const paths = new Set();
  let failure;
  let diagnosticContext;
  let requestSequence = 0;
  const responses = [];
  const proxy = createServer(async (req, res) => {
    const request_id = ++requestSequence;
    const context = diagnosticContext;
    const recordResponse = (source, status, bytes) => {
      if (!sameAccountCohort) return;
      const event = {...responseEvidence(request_id, context, source, status, bytes), method: req.method, path: req.url.split('?')[0]};
      responses.push(event);
      appendFileSync(join(capture, 'http', 'sync-responses.jsonl'), JSON.stringify({...event, url: req.url}) + '\n');
    };
    try {
      const route = req.url.split('?')[0];
      const bytes = await buffer(req);
      if (capture) {
        const request = {
          method: req.method, path: req.url, type: req.headers['content-type'],
          encoding: req.headers['content-encoding'] ?? 'identity', body_base64: bytes.toString('base64'),
          ...(sameAccountCohort && {request_id, context})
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
        recordResponse('emulated_404', 404, Buffer.from('{}'));
        res.writeHead(404).end('{}');
        return;
      }
      const reply = await fetch(origin + req.url, {
        method: req.method, redirect: 'error', body: bytes.length ? bytes : undefined,
        headers: {authorization: req.headers.authorization, 'content-type': 'application/json'}
      });
      if (reply.ok) paths.add(route);
      const responseBytes = Buffer.from(await reply.arrayBuffer());
      recordResponse('server', reply.status, responseBytes);
      res.writeHead(reply.status, {'content-type': 'application/json'}).end(responseBytes);
    } catch (error) {
      failure = error;
      try { recordResponse('proxy_error', 500, Buffer.from('{}')); }
      catch (captureError) { failure = captureError; }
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
      const baseline = async (account = syncAccount) => {
        const standalone = run => withRuntime(binary, {syntheticReady: true}, run, {syncAccount: account});
        return model ? legacyRoundTrip(binary, model, account, 'x'.repeat(501) + marker)
          : standalone(a => standalone(b => exercise(a.target, b.target)));
      };
      if (sameAccountCohort) {
        const pair = await collectGatePair(async writerOrigin => {
          // Separate paired cells prevent a control's server rows from entering
          // the treatment. Inside each cell writer and fresh reader share keys.
          const account = {...syncAccount, ...await register(), urk: randomBytes(32)};
          const priorFailure = failure;
          const result = await sameAccountGate(binary, preview, account, privacyCli, capture, push, writerOrigin,
            context => { diagnosticContext = context; }, () => responses,
            cohort === 'same-account-enabled' ? 'controlled_writers' : 'default_off');
          if (failure && failure !== priorFailure) { result.decision = 'HARNESS_FAILED'; result.proxy_error = failure.message; }
          return result;
        });
        for (const result of pair) {
          result.transport = push;
          gateResults.push(result);
          writeFileSync(join(capture, 'same-account-' + push.replaceAll('/', '-') + '-' + result.writer_origin + '.json'),
            JSON.stringify(result, null, 2) + '\n', {flag: 'wx'});
          if (result.decision === 'HARNESS_FAILED') richFailures.push(result);
          console.log('RECORDED', push, result.writer_origin, result.decision, 'qualification HOLD');
        }
        continue;
      }
      if (cohort?.startsWith('unknown-')) {
        const path = join(capture, 'rich-rewrite-' + push.replaceAll('/', '-') + '-' + cohort + '.json');
        let receipt;
        try {
          receipt = await probeUnknownRewrite(binary, preview, syncAccount, privacyCli, cohort, capture, origin, sync);
          if (failure) throw failure;
          assert(paths.has(push), 'Healthy known neighbor used the selected native transport');
          console.log('RECORDED', push, cohort, 'bounded unknown probe; qualification HOLD');
        } catch (error) {
          error = failure ?? error;
          const failed = {decision: 'FAIL', qualification: 'HOLD', cohort, transport: push,
            error: error.message.slice(0, 2000), healthy_transport_observed: paths.has(push)};
          richFailures.push(failed);
          receipt = failed;
          console.log('FAIL', push, cohort, failed.error);
        }
        writeFileSync(path, JSON.stringify(receipt, null, 2) + '\n', {flag: 'wx'});
        continue;
      }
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
        if (richRewrites) {
          const receipt = await mixedOldRewrite(binary, preview, syncAccount, privacyCli, 'known', capture, sync);
          writeFileSync(join(capture, 'rich-rewrite-' + push.replaceAll('/', '-') + '-' + cohort + '.json'),
            JSON.stringify(receipt, null, 2) + '\n', {flag: 'wx'});
          console.log('PASS', push, cohort, 'exact native rich rewrites, both origins');
        }
        if (richRewrites && cohort === 'known') {
          await baseline({...syncAccount, ...await register()});
          console.log('PASS', push, 'separate-account old-only service after rich rewrite attempts');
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
if (sameAccountCohort) {
  writeFileSync(join(capture, 'same-account-summary.json'), JSON.stringify({qualification: 'HOLD',
    receiver_policy: richCohort === 'same-account-enabled' ? 'controlled_writers' : 'default_off',
    scope: 'FIRST SYNC DIAGNOSIS; NO COMPATIBILITY WAIVER', cases: gateResults}, null, 2) + '\n', {flag: 'wx'});
  assert.equal(gateResults.length, 6);
}
assert.equal(richFailures.length, 0, 'Unknown probe failures retained: ' + JSON.stringify(richFailures));
