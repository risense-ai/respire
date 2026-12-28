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


## Native follow-up over 88f5d485

This follow-up addresses the CI runtime-resolution regression and the shared
plaintext identity, automatic historical custody, local control, and recovery
status paths. The task branch remains an isolated draft for main integration
through PR414 targeting Preview.

### Shared changes

- The selected verified Runtime resolves local ownership without parsing cloud
  session bytes. Opt-in local-store state preserves existing native host response
  shapes. Explicit auth, key, account and unlock paths retain their original cloud
  identity, session digest, provider and permission checks.
- Automatic migration checks the verified local parent before historical custody.
  Both supported database filenames participate in the presence checks. A fresh
  absent store reaches normal Runtime selection without credential migration.
- Startup refreshes an earlier readiness snapshot under the same PID, native birth,
  image, roots, profile, account, instance and generation before accepting local
  readiness. Local model, metadata and snapshot controls use verified local owner
  bindings. Snapshot restoration reads historical factors for legacy stores.
- Fixed recovery status uses an existing binding-only DTO. The old status DTO
  retains its strict identity verification. Mutating recovery requires the original
  auth DTO and Paused ownership. Completed recovery journals can be inspected
  while retained cloud JSON is malformed.
- Grant construction reuses the verified image digest and captured serving owner.
  Shared account startup receives the exact issued grant from spawn_serving and
  checks its account and instance against the launched process.

### Scoped Windows observations

The exact original runtime-resolution test failed first with
`model control Runtime manifest is missing`. It then completed using an executable
fixed-read fixture and original native rejection assertions. The executable fixture
implements the fixed identity method with synthetic account projection. Missing manifest, CLI-image
substitution, stale receipt and root/profile/image/process fences remain exercised.
The Linux-only recovery fixture consumer now hashes the executable fixture bytes.

The latest targeted test executables completed the following groups with zero
failures under disposable E-drive profiles and an isolated loopback port.

| Package | Selected group | Completed tests |
| --- | --- | --- |
| CLI | Exact runtime-resolution regression | 1 |
| CLI | Native launch authorization | 47 |
| CLI | Offline keygen receipt and recovery | 23 |
| CLI | Client configuration transactions | 5 |
| CLI | Local initialization precedes credentials | 1 |
| Host control | Identity framing and scope | 3 |
| Host control | Pending startup | 1 |
| Host control | Launch receipt and arguments | 5 |
| Host control | Native helper framing and cleanup | 3 |
| Runtime | Startup exclusion and native receipts | 10 |
| Runtime | Serving identity and native authority | 8 |
| Runtime | Read-only recovery versus auth mutation parsing | 1 |

The total is 108 selected parent tests. Two groups also run an isolated child
assertion. Raw scoped results are in
`E:/respire-preview-targets/p398native-followup-unit.json`.

The real CLI/Runtime fixture completed start/restart for malformed cloud JSON,
retained v1 metadata, retained v3 metadata, migrated anonymous metadata, absent
cloud state and a distinct bound cloud account. Each case kept local readiness
and owner identity, rejected invalid explicit cloud input, and preserved retained
session bytes. Full logout retained the ready local library. The positive
malformed-cloud offline metadata/agent-config and completed-journal recovery
regression completed again in the final six-case replay. That run also rejected
the changed persisted database selection and retained original database bytes.
Raw observations and compiled image digests are in
`E:/respire-preview-targets/p398native-followup-native.json`.

The readonly reviewer identified missing legacy filename routing and a fixture
that renamed a persisted database without updating its supported authority. The
routing now recognizes both filenames. The fixture exercises rename rejection,
checks database bytes and absence of a replacement file, restores the original
filename, and then performs its positive local reads. Production receipt checks
remain in force. The reviewer reported no further concrete shared-boundary
finding in the revised source. This records source review observations only.

### Remaining combined and platform evidence

Native Linux chmod-600/chmod-644 explicit unlock and keyless restart, macOS/ARM,
the Linux-only recovery consumer, and a legitimate converted onememory.db
positive fixture require native CI. The Windows rename fixture covers rejection
of a changed persisted database selection. The actual CLI/MCP library-create replay on this
older Commands base still needs main's independent post-creation scope repair.

The two existing Go real-unlock fixtures still supply session metadata without a
library. Their child stderr was captured as
`runtime failed to initialize the library: prior library requires recovery`.
The original missing-store guard remains enforced. Corrected legacy-library Go
fixtures and their readiness assertions are owned by the Go worker. Raw child
evidence is in
`E:/respire-preview-targets/p398native-followup-go-fixtures.json`.

All builds use isolated E-drive targets. Profiles, tokens, accounts and ports are
synthetic. The source-only branch requires combined integration, native CI and
PR414 robot review before any project-level conclusion.
