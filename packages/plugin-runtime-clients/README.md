# Plugin Runtime clients

Vendorable, zero-dependency HTTP clients for Node 22/24, Bun 1.3.6, and Python
3.8+. Copy the JS module (and its `.d.mts` declaration for TypeScript NodeNext)
or the Python module into a plugin. No package installation or CLI process is
required. Responses remain Runtime JSON; these modules do not duplicate SDK DTOs.

```js
import { RuntimeClient } from './js/respire-runtime-client.mjs';
const runtime = new RuntimeClient();
const results = await runtime.recall({ query: 'project decisions', limit: 5 });
```

```python
from respire_runtime import RuntimeClient
runtime = RuntimeClient()
results = runtime.recall({"query": "project decisions", "limit": 5})
```

Both clients discover lazily; `connect()` explicitly verifies discovery first.
The JS API is asynchronous; Python is synchronous. JS option/method names use
camelCase, Python uses snake_case (`mainDataDir` / `main_data_dir`,
`expectedScope` / `expected_scope`, `ownerHandshake()` / `owner_handshake()`,
`queryLog()` / `query_log()`, `containsSecret()` / `contains_secret()`).

| Behavior | Shared contract |
| --- | --- |
| Main root | Explicit main data directory, then `RSRS_DATA_DIR`, then `~/.rsrs` |
| Discovery | Explicit `url` or `port`; otherwise `runtime/endpoint.json` verified with `/v1/health`; otherwise `RSRS_RPC_PORT`; otherwise `15169` |
| Discovery failures | Only an unreachable/timed-out endpoint advances to the port. Invalid metadata, identity mismatch, denied access, and invalid health fail explicitly. Root `runtime.json` is never read. |
| Local Bearer | Explicit `token`, then `RSRS_RPC_TOKEN`, then `<main_data_dir>/runtime/token` |
| Remote profiles | Any explicit URL/port, including a loopback tunnel, uses only its explicit `token`. It never reads local discovery, environment credentials, token files, or owner secrets. `remote: true` also requires an explicit target. |
| Owner access | `GET /v1/query-log` requires `auth.handshake.v1`; derive the canonical one-use HMAC proof from `runtime/.owner-credentials-<instance_id>/secret`, exchange it for a query-log lease, and use only that lease. No ordinary Bearer fallback, persistence, or automatic replay. |
| Writes | Pin identity at discovery, recheck health before guarded mutations, and submit `expected_scope` containing `account_id`, `instance_id`, `generation`, plus `space_id` and `data_dir` when present. An explicit option or payload scope must match the pinned identity, including supplied optional fields. Missing identity rejects guarded writes. |
| Secret check | Block recognizable keys, tokens, private-key PEMs, and credential assignments recursively before discovery or submission. Remove sensitive fields before retrying; nothing is silently redacted. This heuristic cannot identify every secret. |
| Deadlines | `timeouts` uses milliseconds: health/handshake `3000`, recall/reads `18000`, candidates/writes `60000`. Override individual tiers when needed. |
| Failures | `RuntimeError.code` and `status` preserve HTTP problems, including the decoded `problem`. Client `phase` identifies `connect_health`, `prewrite_health`, or `request`; `serverPhase` / `server_phase` preserves the server problem phase. Redirects are never followed and writes are never retried. |
| Health retries | `connect()` and `health()` retry a retryable HTTP 503 at most once after 150 ms, within the original health budget. `retryable: false` suppresses retry. No write is replayed. |
| Cancellation | JS accepts `options.signal` / `client.signal`; an aborted caller receives `cancelled`, including during health backoff. |

`recall(payload)`, `candidates(payload)`, and `write(payload)` POST to
`/v1/memories/recall`, `/v1/memories/candidates`, and `/v1/memories`.
`resolve(prefix)` GETs `/v1/memories/resolve?prefix=...`; ambiguous IDs preserve
HTTP 409. `receipt(operationId)` GETs `/v1/memories/receipts/{operationId}` once,
without polling or resubmitting the write. IDs and query values are URL-encoded.
`request(method, '/v1/...', payload)` supports other JSON routes under the same
auth, secret, and write-scope rules. Recall and candidates are read-only POSTs;
diary search uses `GET /v1/diary/search`. These reads do not receive a write scope.
`POST /v1/query-log/mark` also keeps its strict payload unchanged, without an
injected `expected_scope`.

Pass the intended scope explicitly when selecting a known library. Otherwise the
first verified health response pins the write identity. The server must enforce
the submitted scope atomically; the client health check alone cannot close an
account-switch race. Optional fields are compared when both scopes report them;
Runtime validates the selected write space, which health need not report as `space_id`.
Keep operation IDs/idempotency keys in write payloads and
look up receipts after an uncertain outcome instead of automatically retrying.

The protocol additions tracked by [#215](https://github.com/risense-ai/respire/issues/215)
are prerequisites for extended writes, candidates, resolve, and persistent
receipts. Older Runtime health can support reads and owner handshake but cannot
support guarded writes without the identity fields. Missing endpoints remain
HTTP errors; there is no legacy RPC fallback. Windows owner-secret access relies
on Runtime's owner-only DACL; Unix also checks ownership and private modes.

Run offline unit tests from the repository root:

```sh
node --test packages/plugin-runtime-clients/js/respire-runtime-client.test.mjs
bun test packages/plugin-runtime-clients/js/respire-runtime-client.test.mjs
python -B -m unittest discover -s packages/plugin-runtime-clients/py -p 'test_*.py'
node scripts/check-guardrails.mjs
git diff --check
```

Tests use temporary roots and loopback HTTP fixtures, including a 100 KB+ Unicode
write. They do not establish real-binary acceptance. Live integration requires
an isolated Runtime profile with the #215 protocol; never use the live user root.
