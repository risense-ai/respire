// Basic REST fields through real sync. Extended metadata keeps its separate gate.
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
