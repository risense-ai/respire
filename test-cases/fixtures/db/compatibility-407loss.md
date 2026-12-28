# Preview #407 loss-preservation draft

Historical receipt for the initial draft. The independent audit's recovery,
count-plan and discovery/lifecycle findings are addressed in the
[focused follow-up](compatibility-407-recovery.md). Its results and limitations
supersede the corresponding initial-draft gaps below.

Isolated draft on `task/p407loss`, based on
`daef377a964fb2be8366fe03c8683ed6f783f895`. No integration, independent
acceptance, issue closure or release verdict. Rerun after prerequisite #405 PASS
and against the resulting candidate. Source and fixtures are synthetic only.

## Reproduced failure

The #363 [historical observations](history-363.md) and #362
[wire inventory](inventory/wire.md) require preserving raw kind/tags, ordered
links, metadata, nested extension values, full bodies and separate envelope
values. Historical binary receipts are reference evidence, not rerun here.

Before this change, an inbound contract-zero rewrite from raw tags
`" a, b ,,a "` to `"a,b,a"` replaced a clean existing structured head without
retaining an original. Compiled synthetic tests reproduced this separately for
V1 and V2: `tag normalization silently lost raw tags`, observed history count 0
instead of 1. The richer lower-contract fixture instead hit the old generic
`incoming version would discard richer fields` error. That refusal retained no
durable conflict diagnostic and blocked the incoming edit.

## Functional boundary

The shared structured receive helper now preserves the complete original before
applying the incoming body, inside the caller's existing immediate transaction.
The incoming version is applied exactly; no fields are merged or invented.
Pending local edits, diary protection, V1 timestamp ordering, V2 revision ordering,
authenticated decoding and explicit empty-tombstone semantics remain upstream.

Preservation triggers on these observable differences:

- Raw kind becomes its trimmed lowercase spelling.
- Raw comma tags become their trimmed, nonempty, comma-joined representation.
- A nonempty supersedes/superseded_by link changes.
- Ordered links lose or change an existing position, including duplicates.
- Nondefault metadata loses or changes an existing value or key.
- An opaque extension loses or changes a value, nested key or array position,
  including explicit null. Additions that retain all existing values are direct.

These are signatures, never claims about the writer or its intent. An intentional
metadata/link change can also produce a recoverable conflict; it is applied,
not rejected. Ordinary title/content/reparent/soft-delete operations that retain
these facts do not create recovery history. Arbitrary intended kind/tag changes
outside the normalization signatures remain direct. There is no claim that the
unchanged wire can reveal which unrelated scalar changes were intentional.

One encrypted original and its fixed diagnostic reuse `sync_inbox` and
`sync_conflict_analysis`. Each local-only namespace is
`local:compatibility:<random UUID>`, revision 1, status `conflict_saved`.
It is explicitly local evidence, never a fabricated server revision. No table,
column, server field, endpoint, request header, retry envelope or outgoing
operation is added. Device/modified_by tags do not identify writers.

The original includes every typed payload field plus id, routing user, outer
timestamp and deletion bit. Full long Unicode bodies and divergent inner values
are compared independently by decrypting the saved blob and parsing JSON.
Snapshots survive maintenance and reopening under existing unresolved-conflict
retention. Default conflict inspection, metadata inspection and sync conflict
counts expose them. The diagnostic is `incoming_compatibility_field_loss`.

The path performs one primary-key lookup and decodes the previous structured
record. Unchanged metadata/extensions avoid JSON comparison allocations. A loss
signature serializes and encrypts one original and serializes its sealed wire;
two indexed conflict inserts precede the normal record write. No library scan or
new worker is introduced. Performance budgets have not been measured here.

## Reproduction commands

Windows x64, Rust 1.95 toolchain. From the assigned worktree in a disposable
PowerShell process, retain provisioned dependency/cache locations and isolate
the homes, data and build target:

~~~powershell
$env:CARGO_HOME = 'C:/Users/tb16p/.cargo'
$env:RUSTUP_HOME = 'C:/Users/tb16p/.rustup'
$env:ORT_CACHE_DIR = Join-Path $env:LOCALAPPDATA 'ort.pyke.io'
$env:CARGO_TARGET_DIR = 'E:/rust-targer-temp/p407loss'
$env:RSRS_CORE_TEST_MODE = '1'
$profileRoot = Join-Path (Get-Location) 'target/p407loss-profile'
New-Item -ItemType Directory -Force $profileRoot | Out-Null
$env:HOME = $profileRoot
$env:USERPROFILE = $profileRoot
$env:RSRS_DATA_DIR = Join-Path $profileRoot 'data'
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage transport::local::sync:: -- --nocapture
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage transport::local::conflict -- --nocapture
cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage transport::local::structured_record::structured_capture -- --nocapture
git diff --check
~~~

The first compile exhausted D: space. Only this task's build output was moved
to the dedicated E: target. A broader sync run initially omitted the documented
Core test-provider flag and six tests reported `test provider is disabled`.
Those runs are not regression receipts; results below use the corrected flag.

## Evidence and remaining gaps

The seven compatibility tests cover both receive protocols, complete originals,
ordinary edits/reparent/soft-delete, metadata and nested/null extension loss,
link ordering/duplicates, restart/maintenance, duplicate delivery, supported
restore, no automatic upload echo, atomic rollback, V2 deferred publication after
receipt and refusal to overwrite unreadable local authority.

Observed on the final implementation: sync filter 47 successful, 0 failed,
1 ignored; conflicts filter 25 successful, 0 failed; structured capture filter
8 successful, 0 failed. Documentation and repository guard checks reported no
violations, and `git diff --check` was clean. These are component results, not
a #407 or prerequisite verdict. Local execution logs are under the ignored
`target/p407loss-*.log` paths; the focused commit body records commands.

- Opaque top-level or nested unknown metadata is retained and independently
  decryptable in full. Existing `restore_sync_version` validation can refuse it.
  The rich fixture asserts the refusal leaves the applied head and retained
  original unchanged. Supported raw-tag history restores and seals normally.
  This does not prove product recovery for unsupported metadata; #407 remains
  blocked on that gap, rather than excluding those records from its scope.
- Local evidence appears as historical-epoch conflict evidence. Existing server
  resolution APIs cannot resolve these local namespaces. Original retention is
  indefinite under the existing unresolved-conflict policy; this draft adds no
  local dismissal/cleanup policy.
- Only an already-present complete structured head can be protected. A first
  pull containing an already-lossy remote value cannot reconstruct missing data.
- Required packaged old/new binaries, unchanged deployed-server configuration,
  both real cross-version directions, other operating systems, resource budgets,
  and real Runtime/CLI/GUI E2E are UNTESTED here. The frozen pending-conversion
  oracle test is ignored when its separately generated prerequisite is absent.
- Fresh independent review and prerequisite replay are outstanding. No production
  library, live account, keyring, public service or release artifact was used.
