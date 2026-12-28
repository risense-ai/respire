# Native serving identity draft (#398)

This is isolated Preview implementation evidence, not an integration, approval,
prerequisite verdict or release qualification. Base:
`aacf95f0e65f2e18c88e021e33058835701e6223`, branch `task/p398native`.

## Scope

The host reads serving identity through `VerifiedRuntime::serving_account` and
Runtime's existing `--profile-identity-internal` reader. The inherited helper
transport shares framing, bounded I/O, child birth, deadline, exit and cleanup.
Cloud account/session digests remain separate private-control bindings. Native
grants, expected serving account, root/profile, image, process and launch receipts
remain checked. Fixed offline metadata reads retain their existing binding rules.

Runtime's native launch authorizer uses the same verified `profile_identity`.
Key and identity results resolve the serving owner independently of their cloud
receipt. Structured readiness remains consistent during owned maintenance;
dispatch and sync are still paused. Hosts wait for the existing `startup_complete`
signal before considering credentials. Missing legacy signals retain old behavior.
Full logout requires an absent cloud session and either verified local readiness
or the original locked legacy state.

No App/service source, main's `rpc_serve.rs`, headless credentials fixture,
CLI definitions, history implementation or Go adapter was changed.

## Builds and isolation

Windows development binaries, with separate E-drive targets:

```powershell
$env:CARGO_TARGET_DIR='E:/respire-preview-targets/p398native'
cargo build --manifest-path apps/cli/Cargo.toml -p respire --bin rsrs
$env:CARGO_TARGET_DIR='E:/respire-preview-targets/p398native-runtime'
cargo build --manifest-path apps/runtime/Cargo.toml -p respire_runtime --bin rsrs-runtime
```

Both builds completed with warnings and no build errors. CLI SHA-256:
`1eaefda222103a6d980c0ea1d5ea777b1b04dd0e56b72fa4d8cf8fc907cf605a`.
Runtime SHA-256:
`9b8bf1961c9b83fafed9b626e79f40dfb61da2dad5ae1352fc34a9ccda18310e`.

Test processes used disposable HOME, USERPROFILE, APPDATA, LOCALAPPDATA and
RSRS_DATA_DIR, synthetic sessions, empty model paths and nondefault loopback
ports. No live profile or default port 15169 was used. Runtime created the fixture
library through the supported explicit creation API; clients did not open SQLite.

## Real Windows CLI and Runtime

```powershell
node apps/cli/scripts/test-serving-identity.mjs E:/respire-preview-targets/p398native-runtime/debug/rsrs-runtime.exe E:/respire-preview-targets/p398native/debug/rsrs.exe
```

The final command completed successfully and printed:

```text
OBSERVED native CLI start/restart local=ready cloud=absent invalid-cloud-file=ignored explicit-unlock=rejected owner=stable
OBSERVED native CLI start/restart local=ready cloud=bound invalid-cloud-file=ignored explicit-unlock=rejected owner=stable
```

The bound case also completed `logout --full`, verified the session was absent,
and verified that the library remained ready under the same serving owner.
The fixture uses synthetic installed metadata and is not a release artifact test.
Windows does not emulate Linux-only unbound env credential custody.

## Regression observations

Rust test executables were built with `cargo test --no-run` in their isolated
E-drive targets, then invoked under disposable profile environments with the
following filters and `--test-threads=1`:

| Package | Filter | Observed completed tests |
| --- | --- | --- |
| CLI host-control | `serving_identity::` | 3 |
| CLI host-control | `exchange::` | 3 |
| CLI host-control | `lifecycle_io::startup_tests::` | 1 |
| CLI | `autostart::supervise::launch_authorization::` | 46 |
| CLI | `autostart::supervise::offline_keygen::` | 23 |
| CLI | `rpc::tests::startup_waits_for_local_initialization_before_cloud_credentials` | 1 |
| Runtime | `startup_identity::` | 8, including an isolated child regression |
| Runtime commands | `structured_readiness_stays_consistent_during_host_maintenance` | 1 |

Each selected test completed with zero failures. `git diff --check`, JavaScript
syntax checking and the changed Rust source 600-line budget check completed.
The repository-wide suite was not run; verification stayed targeted as requested.

Temporarily restoring only the baseline native `current_context` implementation
made `launch_context_uses_verified_library_owner_independently_of_cloud_session`
fail. Restoring the fix made the selected Runtime startup tests complete again.
The real binary fixture also reproduced the maintenance readiness inconsistency,
the premature credential attempt during startup, and the full-logout blanket
locked-store assertion before their native fixes.

## Remaining evidence

True Linux headless keygen, empty/denied native keyring matrices, and the combined
fresh-keygen path with main's later App changes remain UNTESTED here. They require
native CI and a rerun after integration and prerequisite evidence. CRUD/recall,
packaged releases, GUI, Go handoff and the full Project 5 matrix are outside this
targeted native run. No issue, gate or overall Project 5 verdict is asserted.
