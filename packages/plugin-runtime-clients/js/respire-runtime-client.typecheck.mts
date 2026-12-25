import { RuntimeClient, RuntimeError, containsSecret, TIMEOUTS } from './respire-runtime-client.mjs';
import type { Json, Scope, Health, OwnerLease } from './respire-runtime-client.mjs';

// Compile with --strict --noEmit --module NodeNext --moduleResolution NodeNext.
export async function checkNodeNextTypes(): Promise<Json> {
  const scope: Scope = { account_id: 'test-account', instance_id: 'test-instance', generation: 4,
    space_id: 'test-space', data_dir: '/test/profile' };
  const controller = new AbortController();
  const client = new RuntimeClient({ expectedScope: scope, timeouts: { health: TIMEOUTS.health }, signal: controller.signal });
  const failure = new RuntimeError('runtime_unavailable', 'Unavailable', 503, { phase: 'queue_timeout' }, 'connect_health');
  const phase: string | null = failure.phase;
  const serverPhase: string | null = failure.serverPhase;
  void [phase, serverPhase, failure.problem, client.signal];
  await client.connect();
  const health: Health = await client.health();
  if (containsSecret(health)) throw new RuntimeError('contains_secret', 'Unexpected credential metadata');
  const lease: OwnerLease = await client.ownerHandshake();
  void lease;
  await client.recall({ query: 'ordinary text' });
  await client.candidates({ content: 'ordinary text' });
  await client.write({ content: 'ordinary text', expected_scope: { ...scope } });
  await client.resolve('abcd');
  await client.receipt('op-1');
  return client.queryLog();
}
