import assert from 'node:assert/strict';
import {cliTarget} from '../../test-cases/cli-e2e/command.mjs';
import {mcpRoundTrip} from '../../test-cases/plugin-rpc/mcp.mjs';
import {exactBytes} from '../../test-cases/plugin-rpc/transport.mjs';
import {prepareRecall} from './switch-fixture.mjs';

export async function verifyCliCoreWorkflow(cliBinary, runtime) {
  await prepareRecall(runtime);
  const {cli} = cliTarget(cliBinary, runtime);
  const title = 'CLI Core Workflow E2E Note';
  const content = 'Respire CLI core workflow E2E content with UTF-8 verification.';

  const remembered = await cli({
    args: [
      '--json', 'remember', content,
      '--title', title,
      '--tags', 'e2e,cli',
      '--importance', 'important',
      '--force',
    ],
    format: 'json',
  });
  assert.equal(remembered.exit, 0, 'CLI remember failed');
  assert.equal(remembered.data?.command, 'remember');
  assert.equal(remembered.data?.status, 'ok');
  const id = remembered.data?.summary?.id;
  assert(typeof id === 'string' && id.length > 0, 'CLI remember did not return an ID');

  const shown = await cli({
    args: ['--json', 'show', id],
    format: 'json',
  });
  assert.equal(shown.exit, 0, 'CLI show failed');
  assert.equal(shown.data?.status, 'ok');
  assert.equal(shown.data?.details?.entry?.id, id);
  exactBytes(shown.data?.details?.entry?.content, content);

  const recalled = await cli({
    args: ['--json', 'recall', title, '--limit', '10', '--no-related'],
    format: 'json',
  });
  assert.equal(recalled.exit, 0, 'CLI recall failed');
  assert.equal(recalled.data?.status, 'ok');
  const hits = Array.isArray(recalled.data?.details) ? recalled.data.details :
    Array.isArray(recalled.data?.details?.hits) ? recalled.data.details.hits : [];
  assert(
    hits.some(item => item?.entry?.id === id || item?.id === id),
    'CLI recall did not return stored ID',
  );

  const listed = await cli({
    args: ['--json', 'list', '--limit', '20'],
    format: 'json',
  });
  assert.equal(listed.exit, 0, 'CLI list failed');
  assert.equal(listed.data?.status, 'ok');
  const rows = Array.isArray(listed.data?.details) ? listed.data.details : [];
  assert(rows.some(item => item?.id === id || item?.entry?.id === id), 'CLI list did not include stored ID');

  const forgotten = await cli({
    args: ['--json', 'forget', id],
    format: 'json',
  });
  assert.equal(forgotten.exit, 0, 'CLI forget failed');
  assert.equal(forgotten.data?.status, 'ok');

  const afterForget = await cli({
    args: ['--json', 'show', id],
    format: 'json',
  });
  assert(
    afterForget.exit !== 0 || afterForget.data?.status !== 'ok',
    'CLI show should fail after forget',
  );

  // Windows already verifies Junction MCP stdio for en/zh in compiled-scenarios.mjs.
  if (process.platform !== 'win32') {
    const bytes = await mcpRoundTrip(cliBinary, runtime, 'zh');
    console.log('VERIFIED NON-WINDOWS MCP STDIO locale=zh request bytes=' + bytes);
  }
}
