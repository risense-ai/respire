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
  source.receipt.rest_recovery = {coverage: read.status === 200 ? 'READABLE' : 'FAIL', status: read.status,
    code: read.data?.code, phase: read.data?.phase, original: 'privacy-source-' + source.receipt.id + '.json'};
  if (!source.receipt.includeUnknown) {
    assert.equal(read.status, 200, 'Known-field recovery must succeed: ' + JSON.stringify(read.data));
    const p = source.receipt.payload;
    for (const key of ['title', 'content', 'project', 'created_at', 'updated_at', 'parent_id', 'importance',
      'supersedes', 'superseded_by', 'see_also', 'memory_contract', 'summary', 'source_refs', 'valid_until']) {
      assert.deepEqual(read.data[key], p[key], 'Known REST field ' + key);
    }
    assert.deepEqual(read.data.tags, p.tags.split(','));
    assert.equal(read.data.category, p.kind);
  } else {
    assert.equal(read.status, 409, 'Unsupported historical rows require a row conflict');
    assert.equal(read.data?.code, 'unsupported_metadata');
    assert.equal(read.data?.retryable, false);
    source.receipt.rest_recovery.coverage = 'REFUSED_UNSUPPORTED';
  }
  if (source.receipt.includeUnknown) {
    const edit = await target.request({method: 'PATCH', path: '/v1/memories/' + source.receipt.id,
      // Clear dangling historical links in the attempted edit, so unrelated link
      // validation cannot masquerade as an unknown-metadata refusal.
      body: {title: 'synthetic-rejected-edit', parent_id: '', supersedes: '', see_also: []}});
    assert(edit.status >= 400 && edit.status < 500, 'Unknown metadata must explicitly refuse a lossy overwrite');
    source.receipt.edit_refusal = {status: edit.status, code: edit.data?.code,
      classification: 'REFUSED; wire error classification recorded separately'};
  }
}
