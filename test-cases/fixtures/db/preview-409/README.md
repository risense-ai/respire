# Preview #409 offline privacy controls

Draft for the owner of the [loopback replay](../README.md#two-device-loopback-replay).
Gate HOLD pending #405 and fresh candidate evidence. Run from the worktree root
in a disposable PowerShell process with Python 3.12 and the standard library.

~~~powershell
$isolated = Join-Path $PWD 'target/p409'
$env:HOME = Join-Path $isolated 'home'
$env:USERPROFILE = $env:HOME
$env:RSRS_DATA_DIR = Join-Path $isolated 'data'
$env:CARGO_TARGET_DIR = Join-Path $isolated 'build'
New-Item -Force -ItemType Directory -Path $env:HOME,$env:RSRS_DATA_DIR,$env:CARGO_TARGET_DIR | Out-Null
py -3 -I -B test-cases/fixtures/db/preview-409/test_audit.py -v
py -3 -I -B test-cases/fixtures/db/preview-409/audit.py
~~~

The tests create and remove their own synthetic files. For each sink they scan a
clean set, expose two distinct markers in that sink alone and verify the exact
indexes and unchanged peer results. The CLI reads only the fixed staging layout
below. Keep the workspace local, quiescent and free of links. Use a fresh staging
directory for each replay. Keep all captures and manifests outside Git.

## Input under target/p409/replay/

Supply markers.json as a nonempty JSON array of distinct synthetic strings, for
example `["409-title-\u96ea", "409-tail-🌬"]`. Keep the index-to-field map separately.
Use a fresh marker for every business field in the [inventory](../inventory/wire.md),
including nested metadata, extensions, links, diary and the tail after character
500. Include exact serialized variants of constrained values such as numbers and
vectors. Record any unrepresented field as UNTESTED. Keep routing values distinct.

Create six flat directories of regular files. Use complete UTF-8 exports from
the same synthetic run. Each file can also have an outer .gz layer.

| Directory | Export |
| --- | --- |
| http/ | .jsonl requests or .json object/array, including initial uploads, retries, fallback, history and error paths |
| rows/ | .sql plain PostgreSQL dump of stored rows with data |
| history/ | Separate .sql dump of versions, pending server work and historical rows |
| logs/ | .log or .txt text, .json or .jsonl events including client and server diagnostics |
| telemetry/ | .json or .jsonl event objects including error reports |
| backups/ | Independent snapshot exported as .sql, .sql.gz, .zip or .tar[.gz] containing SQL dumps |

For the relay in sync-359.mjs, record method, original path with query, sanitized
noncredential headers and the entire request body before forwarding or retrying.
Preserve raw body bytes using body_base64 with encoding identity, gzip or deflate
(zlib framing). Alternatively use body as decoded JSON, a JSON text string or
null for an empty request. Example JSONL for the decoded form follows.

~~~json
{"method":"POST","path":"/v2/push/batch","body":{"epoch":1,"items":[]}}
~~~

Keep every attempt. At least one nonempty body is required. Exclude authorization,
cookies and credentials during synthetic capture. Use the separate controls on
copies of the actual export formats before relying on a candidate scan.

The SQL reader recognizes pg_dump COPY FROM stdin blocks and single-line INSERT
INTO ... VALUES statements. It scans full text, doubled quotes, JSON escapes,
COPY backslashes and contiguous hex UTF-8 bytes. Counts are COPY lines or INSERT
statements. For custom PostgreSQL archives, supply the complete plain SQL export
from an independently verified offline restore and retain both hashes. Native
binary archives, arbitrary encodings and unsupported wrappers require separate
evidence. The scanner reads trusted, size-bounded synthetic files into memory.
It never executes SQL or extracts archive members to disk.

## Reading the receipt

Exit 1 indicates a marker hit, including when coverage is incomplete. Exit 2
indicates missing or unreadable evidence without a detected hit. Exit 0 means
only that the supplied files scanned without marker hits. Review every UNTESTED
sink. Hashes follow sorted filenames, marker indexes start at zero. Counts and
hashes support reconciliation with the owner's export inventory. A syntactically
valid subset can omit traffic, rows or entire tables. Check completeness against
request IDs, source counts, snapshot time and the replay window independently.

After #405 clears, repeat both commands on the exact packaged candidate's fresh
exports. Record package hashes, platform, protocol and server image/configuration
against [#363](../server-equivalence.md). Verify the strict endpoint allowlists,
independently decrypt the captured ciphertext on a test client and compare every
field to the original synthetic records. Require separate exposed controls for
all six sinks and zero hits in candidate evidence. The report always retains
HOLD for independent review. Missing access, unverified deployment equivalence,
missing decryption or stale evidence keeps #409 open.
