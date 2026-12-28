# Runtime HTTP and LAN

Runtime owns the HTTP control and data plane. CLI, Client2, and plugins consume
its APIs; they do not acquire database authority by choosing a transport.

## Source of truth

- [OpenAPI 3.1](../../contracts/runtime-api/openapi.yaml) defines `/v1/*` requests,
  responses, errors, and operation streams. See [contracts and SDKs](contracts-and-sdks.md).
- [HTTP router](../../apps/runtime/crates/commands/src/runtime_http.rs),
  [v1 router](../../apps/runtime/crates/commands/src/runtime_http/v1.rs), and
  [legacy RPC shim](../../apps/runtime/crates/commands/src/runtime_http/legacy_rpc.rs)
  connect transport admission to the shared command/domain implementation.
- [LAN policy](../../apps/runtime/crates/commands/src/runtime_http/lan_auth.rs),
  [token storage](../../apps/runtime/crates/commands/src/runtime_http/lan_token_store.rs),
  and [token lifecycle](../../apps/runtime/crates/commands/src/runtime_http/lan_token_api.rs)
  own bind validation, credential verification, rotation, and revocation.

The migration baseline is available with
`git show 4848d1b:openspec/specs/runtime-api/spec.md` and
`git show 4848d1b:openspec/specs/architecture-guardrails/spec.md`.
Those commands inspect historical input; the live contract and source links above
are the files to maintain.

## Runtime paths

When device off-mode ends, failed library initialization stays unavailable and
eligible for retry on the next dispatch iteration. A successful locked or
uninitialized inspection completes resume without repeated reopening.

### HTTP dispatch and compatibility

The router admits the connection before dispatching `/v1/*` through typed handlers.
[Transport authorization](../../apps/runtime/crates/commands/src/runtime_http/v1/transport.rs)
captures a `RestScope` containing profile, account, instance, generation, Vault
epoch, and credential identity. Work rechecks this scope before using the serving
library; a stale connection must not act on a replacement account.

Keep `/rpc` and `/api/rpc` in the frozen `legacy_rpc.rs` adapter, at most 200 lines.
`deferred_for_peer` routes existing envelopes into `handle_parsed_http_rpc_deferred`
rather than a second business implementation. Preserve legacy method names and
JSON envelopes for existing local integrations. New integration work uses OpenAPI
HTTP bodies or MCP stdio; see [CLI and MCP](cli-and-mcp.md).

Clients negotiate with `GET /v1/health` capabilities and the supported legacy
health path, never Runtime version comparisons. Errors use the contracted problem
response; authentication or transport failures are not evidence of a legacy server.

Public `/v1/health` discovery reports only `status`, `instance_id`, `capabilities`,
`pid`, `generation`, and `store_ready`. A valid bearer also enables the hashed
`account_id`, profile `data_dir`, `local_total`, and `workspace_mode`; health omits
`session` and the raw account user. An empty `PATCH /v1/memories/{memoryId}` returns
the current item without changing `updated_at` or storing a write receipt, even when the request
supplies an operation ID or idempotency key. The production-router regression is
`empty_patch_preserves_memory_on_production_router`.

A historical row whose metadata Core cannot interpret returns nonretryable
`409 unsupported_metadata` through the existing problem contract. This is a
row compatibility failure, not an unready library; neighboring supported rows
remain readable. Typed metadata errors survive native Core and worker IPC, while
unknown write validation remains enforced. Malformed stored values and genuine
runtime/store failures remain redacted retryable 503 responses. The production
router regression is `unsupported_rich_row_is_a_nonretryable_conflict_on_production_router`.

The recall queue holds up to 32 requests, including up to eight active workers.
Waiting for a worker and owner dispatch share one two-second admission budget.
The owner captures the verified scope, Vault, model selection, database, and
active space, then releases the serving write gate. Up to eight blocking recall
workers open read-only stores with scoped Core index roots. This applies to
memory recall, candidates, diary search/fragments, and deepening plans. Device
spaces share process ownership leases while native directory verification stays
live. Query logging follows recall on the authoritative store and explicitly
targets the captured space. Scope and bearer checks run again before results
leave the worker. In-flight counters keep logout, drain, and model cutover from
overtaking those workers; paused model admission rejects new recalls.

Health has sixteen independent worker permits, including bearer verification.
It never competes for the general authentication budget. Its local count uses
a 20 ms SQLite busy timeout: busy/locked contention returns HTTP 200 with
`local_total: null`; other database errors fail closed with HTTP 503. The
`recall_keeps_health_and_status_responsive` production-router regression delays
recall and hybrid diary search beyond 2.5 seconds while probing health and status.

Problem documents may include `phase`: `queue_full`, `queue_timeout`,
`check_timeout`, `store_not_ready`, or `commit_unknown`. HTTP 503 preserves
`runtime_unavailable`; uncertain memory publication preserves HTTP 409 and
`memory_write_outcome_unknown`. Warning records contain only fixed code/phase
and integer elapsed milliseconds. Shared plugin clients retain the server phase
separately from the client stage (`connect_health`, `prewrite_health`, `request`).
Only connect/health probes retry HTTP 503, at most once after 150 ms within the
original deadline unless `retryable: false`; writes never retry. JS callers may
cancel requests and backoff with an `AbortSignal`.

### Asynchronous operations and SSE

Long operations return `202 Accepted` and `operation_id`. The client reads
`GET /v1/operations/{id}`, subscribes to `GET /v1/operations/{id}/events`, and requests
cooperative cancellation with `DELETE /v1/operations/{id}`. The
[operation routes](../../apps/runtime/crates/commands/src/runtime_http/v1/operations/routes.rs)
and [operation state](../../apps/runtime/crates/commands/src/runtime_http/v1/operations/state.rs)
own receipts and terminal states. SSE uses `text/event-stream`; reconnect cursors
and credential revocation are checked, not treated as permission to restart work
(`scoped_sync_sse_on_production_router`,
`remote_v1_routes_and_live_rest_scope`).

`OperationStatus.phase`, `done`, and `total` are optional structured progress.
Missing `total` means unknown work; zero means a known empty total. For
`switch-diary`, `done` counts fragments. Publish the initial zero, first fragment,
phase changes, and final exact count; throttle only intermediate unknown-total
updates to at most one per 100 ms. Cancellation and watchdog checkpoints still
run on every callback. Terminal snapshots omit all three fields. `message` remains
display text, not a parsing protocol. See [model switching](core-and-models.md)
and [Client2 progress](client2-gui.md#req-ui-003).

### IPv4 bind policy

`validate_host_policy` and `resolve_bind_addr` enforce the same policy for the
argument parser and listener on every supported platform:

| Mode | Accepted input | Listener and published address |
| --- | --- | --- |
| Default | `127.0.0.1`, other literal `127.0.0.0/8` addresses, or `localhost` resolving exclusively to loopback with an IPv4 result | IPv4 loopback; default `127.0.0.1` |
| Opt-in LAN | `--allow-lan` with the default host | One `0.0.0.0:<port>` socket; health and `endpoint.json` still publish `http://127.0.0.1:<port>` |

Reject bare `--host 0.0.0.0`, arbitrary LAN addresses, IPv6 literals, IPv6-only
localhost, and `--allow-lan` combined with a non-default host. Validate a configured
LAN token before binding or Windows detachment. An already running instance with
a different `lan_enabled` value is an explicit startup error
(`ipv4_bind_policy`, `binding_loopback_health_and_probe_mode_mismatch`).

### Credential admission

Loopback is exempt from the LAN transport token, including on the wildcard
listener. It is not exempt from endpoint-level `LocalBearer` authentication.
For loopback `/v1/*` and `/api/runtime/unlock`, accept either `runtime/token` or
`RSRS_RPC_TOKEN` when configured. Never accept the secret represented only by
`lan_token.hash` as a loopback LocalBearer
(`loopback_unlock_accepts_file_and_environment_bearers`,
`remote_v1_routes_and_live_rest_scope`).

For non-loopback peers, `active_token` selects `RSRS_RPC_TOKEN` before the salted
hash in `<main_data_dir>/runtime/lan_token.hash`. Environment tokens require at
least 32 characters and reject ASCII whitespace, control characters, and commas.
Hash reads are bounded and reject links; writes use `durable::replace_file`.
Verify tokens in constant time on each admission, and recheck live credentials
before dispatch or continuing scoped work. Do not freeze the credential in a
`OnceLock` (`hash_round_trip_rotation_and_revoke`,
`corrupt_oversized_and_linked_records_fail_closed`,
`revoked_token_during_body_stream_is_rejected_before_dispatch`).

Remote `Host` and any `Origin` must match the accepted connection's local address,
not `localhost`. MCP SSE advertises that connection address. Missing, wrong,
duplicate, or conflicting token headers return `401`; invalid connection headers
return `403` (`remote_credentials_and_connection_headers`).

## Failure/compatibility rules

Even with a valid LAN credential, non-loopback peers receive `403` for:

- `/api/runtime/lan-token/reset`, `/api/runtime/lan-token`,
  `/api/runtime/unlock`, and `/api/runtime/stop` lifecycle actions;
- `/v1/auth/handshake`, `/v1/host/transactions/login`, and
  `/v1/host/transactions/logout`;
- `PATCH /v1/host/config` containing `proxy_url`;
- `/api/runtime/private-model/*` and `/api/runtime/private-backup/*`;
- RPC `runtime.stop`, `core_config.*`, `cli.exec`, and `model.configure`.

Ordinary authorized `/v1/*`, MCP, health, and the admitted owner routes remain
available remotely, subject to live scope checks. Host config patches without
`proxy_url` remain admissible (`remote_host_operations_are_forbidden`,
`remote_v1_routes_and_live_rest_scope`). The
[owner request boundary](../../apps/runtime/crates/commands/src/runtime_http/v1/owner_request.rs)
and [host config patch](../../apps/runtime/crates/commands/src/runtime_http/v1/host_config_patch.rs)
enforce these distinctions.

Token reset and revoke are serialized. They require loopback, local file Bearer,
and no `Origin` or `Cookie`; missing authentication returns `401`, CSRF-bearing
requests return `403`, and environment-managed tokens return `409`. Reset returns
plaintext once; revoke invalidates it immediately. Both use `Cache-Control: no-store`
(`local_management_auth_csrf_conflict_and_hot_rotation`,
`concurrent_resets_publish_one_current_token`).

Both [Runtime `persist_token`](../../apps/runtime/crates/commands/src/net_rpc.rs)
and [CLI `persist_token`](../../apps/cli/crates/commands/src/rpc.rs) reject links or
reparse points at `runtime/` and `runtime/token`, while allowing OS-level ancestor
symlinks. Publish atomically and preserve Unix mode `0600`
(`persist_rejects_token_and_runtime_symlinks_but_allows_linked_ancestors`,
`persist_token_file_has_private_mode`, `persist_token_rejects_runtime_junction`).

LAN mode assumes a trusted LAN or a Layer-3 encrypted tunnel that preserves the
remote TCP peer. A same-host reverse proxy forwarding to loopback defeats that
peer boundary and is outside this deployment model.

## Local verification

Run from the repository root. Rust commands may need the component's native
dependencies; listing them here is not a claim that they ran.
The route-parity script also requires the installed TypeScript SDK dependencies
(including `js-yaml`) and builds its Rust route-export checks.

```powershell
node apps/runtime/scripts/test-v1-route-parity.mjs
node scripts/check-guardrails.mjs
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands runtime_http::tests::lan_auth
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands scoped_sync_sse_on_production_router
cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_commands persist_rejects_token_and_runtime_symlinks_but_allows_linked_ancestors
cargo test --locked --manifest-path apps/cli/Cargo.toml -p respire_commands persist_token
```
