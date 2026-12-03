# Contracts and SDKs

Two boundaries have different owners: OpenAPI defines Runtime-to-client HTTP
and SSE, while Core ABI defines Runtime-to-Core computation and buffer ownership.
Keep generated types at these boundaries instead of duplicating business DTOs
between components.

## Source of truth

- [Runtime OpenAPI](../../contracts/runtime-api/openapi.yaml) is the canonical
  OpenAPI 3.1.0 document; [fixtures](../../contracts/runtime-api/fixtures/) pin
  representative memory, error, operation-event, and model-catalog payloads.
- [Core ABI contract](../../contracts/core-abi/README.md) defines the in-memory
  host boundary. [Core FFI](../../apps/core/crates/core-ffi/src/lib.rs) implements
  dispatch and ABI status; [Runtime Core SDK](../../apps/runtime/crates/core-sdk/src/lib.rs)
  is the consuming adapter.
- [SDK generation guide](../../packages/README.md) owns Rust, Go, and TypeScript
  generation commands. [E2E instructions](../../test-cases/README.md) distinguish
  fixture, compiled-service, browser, and native acceptance.

The migration baselines are
`git show origin/main:openspec/specs/runtime-api/spec.md` and
`git show origin/main:openspec/specs/prototypes-and-e2e/spec.md`.
Product requirements live in the owning subsystem pages. Code-level checks include
[route parity](../../apps/runtime/scripts/test-v1-route-parity.mjs),
[Client2 guards](../../apps/client2/guards_test.go),
[Runtime guards](../../apps/runtime/crates/commands/src/guard_tests.rs), and
[CLI guards](../../apps/cli/cli/tests/guard_invariants.rs).

## Runtime paths

### OpenAPI to clients

Edit the contract before implementing a new endpoint or changing a wire field.
Regenerate the affected `packages/runtime-sdk-*` clients and land the contract,
Runtime handler, and CLI/Client2 consumers together. Keep
[reviewed route gaps](../../apps/runtime/scripts/v1-reviewed-route-gaps.json) at `[]`.
Route parity checks compare actual routes with the declared contract; schema
goldens verify payloads but cannot prove dispatch or authorization behavior.

| Client | Generator and use | Existing test evidence |
| --- | --- | --- |
| [Rust SDK](../../packages/runtime-sdk-rs/) | Progenitor generates at build time from the local contract using an in-memory OpenAPI 3.0 nullable projection | `round_trips_contract_fixtures`, `optional_nullable_memory_field_preserves_all_three_wire_states` |
| [Go SDK](../../packages/runtime-sdk-go/) | `go generate ./...` consumes unmodified OpenAPI 3.1; Client2 imports the package | `TestGoldenRoundTrips`, `TestRuntimeSDKCapabilityNegotiation` |
| [TypeScript SDK](../../packages/runtime-sdk-ts/) | `openapi-typescript` generates types; `createRuntimeClient` supplies the typed HTTP client | `round-trip memory and catalog through the generated route types`, `round-trip error and nested SSE event JSON payload` |

The projection is a generator compatibility step, not a replacement canonical
contract. Preserve explicit null, absent fields, UTF-8 strings, nested errors,
and operation events. Generated outputs are recreated during builds and must
not be edited by hand. HTTP/SSE handlers still need their own tests.

### Runtime to Core

Runtime supplies buffers, explicit configuration, and callbacks. Core computes
without filesystem, database, keyring, or network I/O. Keep ABI versioning,
status codes, output ownership, and error propagation compatible with the
caller. The contract requires cross-version field compatibility; inspect the
specific decoder rather than assuming every internal request accepts unknown
fields. The current FFI `Request` uses `deny_unknown_fields`.

The Core contract's header/schema/catalog consolidation is described as a
transition; those proposed files are not present in `contracts/core-abi/`.
Use the existing contract and actual FFI symbols, without linking nonexistent
artifacts or claiming that transition is complete. Test the error boundary with
`inference_error_keeps_the_underlying_cause_in_the_abi_response` in
[FFI failure tests](../../apps/core/crates/core-ffi/src/failure_tests.rs).

### E2E and UI preview

The [acceptance scenarios](../../test-cases/README.md) cover health/capabilities, download
cancel, model switch, rollback, space isolation, legacy CLI, legacy RPC, and
model probe/delete. Use [the runner](../../test-cases/runner.mjs) against isolated
profiles and the intended compiled binaries, following its documented setup.
Never substitute synthetic success for a missing Runtime or unavailable model.

UI preview uses [prototype pages](../../prototypes/pages/) and
[Mock Runtime](../../prototypes/mock-api/) in a tokenless sandbox, with bilingual
screenshots or recordings for UI PRs. The
[compiled WebUI workflow](../../test-cases/client2-e2e/compiled-webui/README.md)
exercises actual exported assets against the mock. Native Wails/Runtime
acceptance is a separate run; read-only mock layout cannot establish real data
migration, model inference, or Windows process behavior.

## Failure/compatibility rules

- Reject contract/route drift through route-parity tests and component guards;
  route presence alone does not prove authorization or behavior.
- Preserve capability-driven discovery and supported legacy transport. Do not
  gate behavior on Runtime version strings or hide an auth failure with legacy fallback.
- Keep absent values absent and terminal progress free of stale phase/counts.
  Do not manufacture successful operation receipts or drop error causes.
- Unknown/unreadable config and stale owner identities fail closed. Contract
  updates must not loosen the [LAN red lines](runtime-http-and-lan.md#failurecompatibility-rules).
- Keep app build manifests independent. There is no root Cargo workspace joining
  Core, Runtime, and CLI. Use each component's manifest for builds and tests.
- Keep [all 16 views](client2-gui.md#req-ui-001) and the requirements in their
  owning subsystem references. Schema tests, component guards,
  UI preview, and real E2E each support only the claims they actually exercise.

## Local verification

These commands run from the repository root. Generation writes SDK outputs and
therefore belongs to an implementation change with that write scope; a
documentation-only review need not regenerate unchanged SDKs.
The route-parity script needs the TypeScript SDK dependency tree (including
`js-yaml`) and a working Rust toolchain for its exported-route tests.

```powershell
node apps/runtime/scripts/test-v1-route-parity.mjs
make check
cargo +1.95.0 test --locked --manifest-path packages/runtime-sdk-rs/Cargo.toml
go -C packages/runtime-sdk-go generate ./...
go -C packages/runtime-sdk-go test ./...
npm --prefix packages/runtime-sdk-ts ci --ignore-scripts
npm --prefix packages/runtime-sdk-ts run generate
npm --prefix packages/runtime-sdk-ts run check
npm --prefix packages/runtime-sdk-ts test
cargo test --locked --manifest-path apps/core/Cargo.toml -p respire_core_ffi inference_error_keeps_the_underlying_cause_in_the_abi_response
node --test test-cases/runner.test.mjs test-cases/compiled-sse.test.mjs
node --test prototypes/mock-api/*.test.mjs
node test-cases/client2-e2e/run.mjs
```

For a wire change, also compare against the approved base contract with
`oasdiff breaking <base-contract.yaml> contracts/runtime-api/openapi.yaml`.
The base file must be the review's actual baseline, not a copy of the new contract.
Record command output and environment; mark unavailable checks `UNTESTED`.
