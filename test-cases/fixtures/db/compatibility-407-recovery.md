# Preview #407 local recovery follow-up

Focused follow-up from `794e0d6e2c239869b4f1cdddfaac22f733d59ffb` on
`task/p407loss`, responding to the independent source HOLD at `bde8fa9`.
This is an isolated component draft, not a #407 verdict. The reviewer
conditionally accepts exact complete JSON export as a recovery
alternative; independent verification of the corrected raw representation remains
outstanding. No server, wire, database column or table is changed.

Owners: [history export](../../../apps/runtime/crates/app/src/sync/history_export.rs),
[local paging and decisions](../../../apps/runtime/crates/storage/src/transport/local/sync/local_recovery.rs),
[count query](../../../apps/runtime/crates/storage/src/transport/local/sync/counts.rs),
[Runtime output filter](../../../apps/runtime/crates/commands/src/output.rs),
and [CLI output filter](../../../apps/cli/crates/commands/src/output/render.rs).

## Complete original export

The existing `sync-history --json` output now includes a `record` object when
the selected profile has usable keys. Its fields are id, routing user, outer
timestamp, deletion bit and one authoritative `payload_json` string containing
exactly the authenticated decrypted UTF-8 JSON text. There is no reserialized
`payload` copy. JSON encoding escapes this string in the enclosing document;
decoding that string recovers the original bytes, including whitespace, numeric
lexemes, Unicode escapes, duplicate keys, null/empty fields and omitted defaults.
For example, `emotion:0.123456789` is not rounded through a typed f32.
Syntax checking does not deserialize values into typed fields. Syntactically
valid JSON with malformed/unsupported typed fields still exports completely.
Validated `entry` display is optional and independent; it may normalize data and
is never the recovery source. Unsupported data does not grant write permission.
Runtime and CLI output filters preserve only the declared `details[].record`
business subtree for this command. They continue redacting wire/credential
material elsewhere. Business extension keys that happen to be named `token`,
`ciphertext` or `payload` remain intact inside the explicitly exported original.
Tests exercise this exception and reject it at other paths or for malformed
record wrappers. The exception requires exactly the five envelope fields,
correct envelope types and a syntactically valid JSON string. `payload_json` is
redacted at other paths, for other commands or for an invalid wrapper.

Local export uses the selected profile's existing unlocked keys. It requires
no cloud identity/binding or server request. A locked or undecodable local
page reports `summary.complete_export=false`; it does not claim a complete
recovery artifact. A complete page reports the number of `exported_records`.
An incomplete page uses the existing Warn status/exit 2; queued restoration uses
the existing Pending status/exit 2. These are not success receipts for content
delivery or opaque-record import.

Use the existing command surface in an unlocked, isolated profile:

~~~powershell
rsrs --json sync-history --local-conflicts --id <memory-id> |
  Set-Content -Encoding utf8 original-page-1.json
~~~

Read `summary.next_after`. When non-null, repeat with that exact opaque value:

~~~powershell
rsrs --json sync-history --local-conflicts --id <memory-id> --after <next_after> |
  Set-Content -Encoding utf8 original-page-2.json
~~~

Continue until `next_after` is null, checking `complete_export` on every page.
Omit `--id` to enumerate every local compatibility original in the library.
Each page holds at most 200 items; the extra lookahead determines continuation,
not a retention cap. No unresolved original is discarded by enumeration.
The existing `(epoch,rev)` key identifies the exact original for later control.
Paging orders epochs lexically. It enumerates the retained set existing when
the traversal begins; restart from the first page for new arrivals inserted
before the current cursor. Explicit concurrent user decisions can retire their
selected records. Export pages are explicit local plaintext artifacts.

The supported opaque recovery path is complete JSON export to a user-controlled
file. Read each record's `payload_json` string from that file and write its UTF-8
bytes directly to recover the authenticated payload; do not parse and reserialize
it through PayloadV2 or a generic JSON value. The envelope's id, user,
updated_at and deleted fields remain separate routing/deletion data. Tests encrypt
literal source strings without a typed/value round trip, close the artifact and
keys, reopen the user-owned file, and independently compare source bytes and all
four envelope fields. Export leaves the conflict unresolved, including on decode
or authentication failure; it is not a restore or resolution action.
Current Runtime import/write validation remains strict;
this follow-up does not implement an opaque-record import or silently fabricate
a simpler record. Do not treat successful export as proof that current ordinary
restore can admit future metadata. The reviewer must decide whether this export
path satisfies #407; the author does not make that gate decision.

## Local decisions and retention

To explicitly accept the current live head and retire one local reference:

~~~powershell
rsrs --json sync-resolve --epoch <local-epoch> --rev 1 --head-rev 0 --action keep-current
~~~

This branch is local and requires no cloud binding or server resolution call.
It leaves the live head and pending content operations untouched. It writes a
small receipt to existing `sync_resolutions`; repeated identical decisions are
idempotent, including after payload reclamation. A pending restoration prevents
this decision from prematurely settling its reference. A terminally rejected
restoration remains unresolved until the user explicitly decides otherwise.

For a supported original, existing `sync-restore --epoch <local-epoch> --rev 1`
creates an ordinary captured content operation using the profile's unlocked
keys. The original and its queued local reference remain retained until content
acceptance (`applied` for V2 or accepted `legacy` for V1). Only then is a local
restore receipt recorded. Local references never enter server disposition
requests. A saved conflict/rejection is not acceptance. Existing reset semantics
invalidate stale queued references and preserve the unresolved original.

Existing maintenance may reclaim the settled original and analysis only after
the explicit decision or accepted restoration. It retains compact resolution
receipts. There is no blanket count/age cap and no automatic unresolved cleanup.

## Scoped conflict count

The audit's OR predicate reproduced `SCAN i` over `sync_inbox`, with correlated
analysis/resolution probes. The follow-up uses two scalar counts: one indexed
current-epoch inbox query and one analysis-led local count with exact inbox
primary-key probes. The latter excludes the current epoch to prevent double
counting. No new table, column, counter, index or history store is introduced.
The pre-existing undecodable-evidence count is unchanged.

The regression checks `EXPLAIN QUERY PLAN` with 10,000 unrelated old inbox rows,
one current conflict and one local original. It rejects `SCAN i` and requires
an epoch-indexed `SEARCH i`. The observed plan is recorded in the test log.

## Verification and boundaries

Use the same isolated homes, `RSRS_DATA_DIR`, provisioned Cargo/ONNX caches,
`RSRS_CORE_TEST_MODE=1` and `E:/rust-targer-temp/p407loss` target as the
[initial receipt](compatibility-407loss.md). All fixtures are synthetic and
commands run offline. Focused commands and final observed results are recorded
in the commit body; logs are ignored under `target/p407loss-followup-*.log`.

Observed on Windows x64 with Rust 1.95.0: storage sync 50 successful and one
fixture-dependent ignored test; conflicts 25 successful; capture 8 successful;
typed export/file recovery 1 successful (historical, superseded by raw-byte
tests); Runtime compatibility command checks
6 successful; Runtime output checks 11 successful; CLI paging/rendering checks
2 successful; CLI output checks 12 successful. Each group reported zero failures. The ignored frozen pending
oracle requires its separately generated fixture and is not a qualification
receipt. Staged repository guardrails and documentation checks reported no
violations, and the staged diff whitespace check was clean.

The P1 raw-export correction replaces the historical typed-export oracle.
Its fixtures seal raw source text directly, including whitespace, numeric
lexemes, Unicode escape spelling, duplicate keys, explicit null/empty values,
omitted defaults and a body beyond 4 KiB. App tests compare the recovered string
byte-for-byte after reopening the user-owned artifact and separately compare
all routing/deletion fields. Other cases exercise typed-parse failures, JSON
outside the typed record shape, optional display and authentication/syntax
refusal. Command tests check exact raw export across 201 records and prove that
both successful and failed export preserve unresolved evidence through
maintenance and reopening. Both output-filter suites exercise the raw wrapper
and continue rejecting misplaced or malformed exports. Native binary replay
and independent audit remain separate qualifications.

Coverage includes exact opaque JSON export/file recovery without weakening
outbound validation; 201 distinct originals across pages; restart, unresolved
byte preservation and idempotent explicit reclamation; indexed count plans;
supported queued restore acceptance versus rejection; no server dispositions;
and the real command parser/executor's paged export, locked-page warning and
local control paths without cloud configuration.

Required packaged old/new-client traffic, unchanged deployment qualification,
other operating systems, GUI behavior, resource budgets, independent replay
and the full #407 prerequisite closure remain outside these component results.
No source-audit HOLD is declared cleared by the author. Rerun against the
integrated candidate after prerequisite PASS and obtain reviewer agreement.
