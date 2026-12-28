// Basic REST fields through real sync; bounded historical metadata refusal below.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';

export async function privacyRecord(client, markers) {
  const marker = () => {
    const value = randomUUID();
    markers.push(value);
    return value;
  };
  const body = {
    title: marker(), content: 'x'.repeat(501) + marker(),
    tags: [marker(), marker()], project: marker(),
    category: 'context', importance: 'trivial'
  };
  const created = await client.request({method: 'POST', path: '/v1/memories', body});
  assert.equal(created.status, 201, JSON.stringify(created.data));
  const path = '/v1/memories/' + created.data.id;
  const check = async target => {
    const result = await target.request({method: 'GET', path});
    assert.equal(result.status, 200);
    for (const key of ['title', 'content', 'tags', 'project']) {
      assert.deepEqual(result.data[key], body[key], 'Privacy fixture field ' + key);
    }
  };
  await check(client);
  return check;
}

export async function historicalPrivacyRecord(target, source) {
  const read = await target.request({method: 'GET', path: '/v1/memories/' + source.receipt.id});
  // Unknown nested extensions remain preserved/exportable, never authorized for lossy edits.
  assert.equal(read.status, 503, JSON.stringify(read.data));
  assert.equal(read.data.code, 'runtime_unavailable');
  assert.equal(read.data.phase, 'store_not_ready');
  source.receipt.rest_recovery = {coverage: 'UNTESTED', status: read.status, code: read.data.code,
    phase: read.data.phase, original: 'privacy-source-' + source.receipt.id + '.json'};
  const sync = await target.request({method: 'POST', path: '/v1/sync/trigger', body: {}});
  assert.equal(sync.status, 409, JSON.stringify(sync.data));
  assert.equal(sync.data.code, 'sync_unconfigured');
  source.receipt.sync_admission = {status: sync.status, code: sync.data.code};
  console.log('UNTESTED historical extended V2/V1 egress and receiving-client recovery: default isolated metadata gate; REST sync_unconfigured');
}
