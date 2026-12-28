import assert from 'node:assert/strict';
import {channel} from 'node:diagnostics_channel';
import {loadScenarios, runScenario} from '../../test-cases/runner.mjs';
import {withRuntime} from '../../test-cases/targets.mjs';
import {mcpRoundTrip} from '../../test-cases/plugin-rpc/mcp.mjs';
import {cliTarget} from '../../test-cases/cli-e2e/command.mjs';
import {prepareProbeAndDelete, prepareRecall, prepareSwitch, settledSwitchTarget} from './switch-fixture.mjs';
import {runDownload} from './download-fixture.mjs';
import {verifyPluginTransport} from './plugin-transport.mjs';
import {verifyHeadlessCredentials} from './headless-credentials.mjs';
import {verifyCliFreePlugins} from './cli-free-plugins.mjs';
import {verifyCliCoreWorkflow} from './cli-core-workflow.mjs';
import {verifyCliInject} from './cli-inject-e2e.mjs';
import {verifyGoldenDbUpgrade} from './golden-db-upgrade.mjs';

// The scenario runner reports "HTTP status mismatch" without the received status.
channel('undici:request:headers').subscribe(({request, response}) => {
  if (request.method === 'POST' && request.path === '/v1/models/switch') {
    console.log('Model switch admission: expected HTTP 202, received ' + response.statusCode);
  }
});

const [binary, cli, downloadBinary] = process.argv.slice(2);
// This entry runs current native builds. Historical controls keep withRuntime's legacy default.
const fixture = {syntheticReady:true, initialization:'plaintext-create'};
const compiledIds = ['E2E-001', 'E2E-002', 'E2E-003', 'E2E-004', 'E2E-005', 'E2E-006', 'E2E-007', 'E2E-008'];
const scenarios = (await loadScenarios()).filter(scenario => compiledIds.includes(scenario.id));
assert.deepEqual(scenarios.map(scenario => scenario.id), compiledIds);
let passed = 0;
let skipped = 0;
for (const scenario of scenarios) {
  const target = scenario.target === 'cli' ? 'CLI' : scenario.target ? 'LEGACY RPC' : 'RUNTIME';
  const label = 'COMPILED '+target+' '+scenario.id+' '+scenario.title;
  try {
    if (scenario.id === 'E2E-002') {
      await runDownload(downloadBinary, scenario);
      console.log('PASS '+label);
      passed++;
      continue;
    }
    const models = ['E2E-003', 'E2E-004'].includes(scenario.id);
    const probeDelete = scenario.id === 'E2E-008';
    // Only advertise inputs with an actual offline staging implementation.
    const provided = models ? [scenario.id === 'E2E-004' ? 'rollbackModel' : 'switchModel'] : [];
    const missing = (scenario.inputs ?? []).filter(key => !provided.includes(key));
    if (missing.length) {
      console.error('SKIP '+label+' — missing staged offline input: '+missing.join(', '));
      skipped++;
      continue;
    }
    await withRuntime(binary,fixture,async runtime => {
      const inputs = models ? await prepareSwitch(runtime,scenario.id === 'E2E-004') :
        probeDelete ? await prepareProbeAndDelete(runtime) : {};
      const target = (models || probeDelete) ? settledSwitchTarget(runtime) :
        scenario.target === 'cli' ? cliTarget(cli,runtime) : runtime.target;
      await runScenario(scenario,target,inputs);
      if (scenario.id === 'E2E-007') await verifyPluginTransport(runtime);
    },{deviceLocal:models || probeDelete || scenario.id === 'E2E-005'});
    if (process.platform === 'win32' && scenario.id === 'E2E-007') {
      for (const locale of ['en', 'zh']) {
        const bytes = await withRuntime(binary, fixture, async runtime => {
          await prepareRecall(runtime);
          return mcpRoundTrip(cli, runtime, locale);
        }, {junction:true, deviceLocal:true});
        console.log('VERIFIED WINDOWS JUNCTION MCP STDIO locale=' + locale + ' request bytes=' + bytes);
      }
    }
    console.log('PASS '+label);
    passed++;
  } catch (error) {
    if (error.cmd?.includes('Set-Acl')) {
      const code = Number.isInteger(error.code) ? error.code : 'unreported';
      const signal = ['SIGTERM','SIGKILL'].includes(error.signal) ? error.signal : 'unreported';
      console.error('FAIL '+label+' — synthetic ACL setup expected exit 0; exit='+code+' signal='+signal+' killed='+(error.killed===true));
    } else {
      console.error('FAIL '+label+' — '+error.message);
    }
  }
}
let failures=scenarios.length-passed;
try {
  await verifyHeadlessCredentials(binary, cli);
  console.log('PASS COMPILED HEADLESS CREDENTIALS');
} catch (error) {
  failures++;
  console.error('FAIL COMPILED HEADLESS CREDENTIALS — '+error.message);
}
try {
  await withRuntime(binary, fixture, verifyCliFreePlugins, {deviceLocal:true});
  console.log('PASS COMPILED CLI-FREE PLUGINS');
} catch (error) {
  failures++;
  console.error('FAIL COMPILED CLI-FREE PLUGINS — '+error.message);
}
try {
  await withRuntime(binary, fixture, runtime => verifyCliCoreWorkflow(cli, runtime), {deviceLocal:true});
  console.log('PASS COMPILED CLI CORE WORKFLOW');
} catch (error) {
  failures++;
  console.error('FAIL COMPILED CLI CORE WORKFLOW — '+error.message);
}
try {
  await verifyCliInject(cli);
  console.log('PASS COMPILED CLI INJECT');
} catch (error) {
  failures++;
  console.error('FAIL COMPILED CLI INJECT — '+error.message);
}
try {
  await verifyGoldenDbUpgrade(binary);
  console.log('PASS COMPILED GOLDEN DB UPGRADE');
} catch (error) {
  failures++;
  console.error('FAIL COMPILED GOLDEN DB UPGRADE — '+error.message);
}
console.log(`SUMMARY passed=${passed} skipped=${skipped} failures=${failures} preflight=false`);
process.exitCode=failures ? 1 : 0;
