# apps/cli

Hosts the CLI, TUI, `rsrs mcp` stdio bridge, IDE injection, and independent Runtime launcher imported for OpenSpec `003` (`CARD-007`). See [SOURCE-PROVENANCE.md](SOURCE-PROVENANCE.md) for the exact revision and import exclusions, and [MIGRATION-STATUS.md](MIGRATION-STATUS.md) for verification and outstanding migration gates.

- Owns an independent `Cargo.toml` and `Cargo.lock`;
- Does not link `apps/runtime`, `apps/core`, `storage`, `core-sdk`, `app`, or `axum`;
- Still retains the legacy host HTTP boundary and host safety mechanisms described in the migration status. The import is not ready for final acceptance;
- Uses the frozen legacy protocol and HTTP transport. Operation inspection and explicit library creation use the generated Rust SDK.

### Create a local library in Preview

Run `rsrs --json library-create --profile <absolute-profile-directory>` to
confirm the selected profile. Memories are stored in plaintext. Anyone with
read access to the library or a portable backup can read them.

The running local Runtime must publish its endpoint, accept the existing
loopback bearer and report an uninitialized library with `readiness.v1` and
`library.create.v1`. After an uncertain reply the CLI checks health once.
Confirmation accepts only the expected local owner and next generation on the
same Runtime process, instance and profile, using the original loopback bearer.
Lost replies remain unconfirmed and are never replayed automatically.
Review `summary.local` and the selected profile before issuing another write.

### Preview backups and external SQLite readers

Use `rsrs --client-only backup portable.db` against a verified owned Runtime,
with an unused path in a private directory.
Runtime includes committed WAL changes. Anyone with file access can read
plaintext, including retained history. The standalone copy excludes access
grants and the original store handoff. Keep the original database, private
rollback image and ownership records together for recovery.

An external agent can read a complete snapshot with stock Python and SQLite.
Pass the backup path as the first argument to this script.

```python
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

uri = Path(sys.argv[1]).resolve(strict=True).as_uri() + "?mode=ro"
with closing(sqlite3.connect(uri, uri=True)) as db:
    for row in db.execute("""
        SELECT id, title, content, kind, tags, project, importance, parent_id,
               created_at, updated_at
        FROM memory_entries ORDER BY id
    """):
        print(row)
```

The view returns active rows with full content. A live reader needs access
to the WAL and shared memory. Reopen to see later commits. If access fails,
use a fresh Runtime backup. Copying the live main file alone can miss writes.

To keep a named snapshot, run these client-only commands against a verified
owned Runtime with the original Preview library selected. Use the full ID
from `details.snapshots` and an absolute
path to a new directory under a private parent.

```sh
rsrs --client-only --json snapshot create --note "Before import"
rsrs --client-only --json snapshot list
rsrs --client-only --json snapshot restore-detached <id> --destination <absolute-directory>
```

Runtime checks the owner, source and manifest and returns `details.path`.
Read the recovered `detached.db` with the script above. The directory must
be unused. The active library keeps later edits and the copy stays offline
with its pending history detached. For a writable transfer of active
memories, run `rsrs --client-only export entries.json` on the
source and `rsrs --client-only import entries.json` against a verified owned
Runtime in a separately selected, unbound
Preview profile. Import remaps IDs and deduplicates content. Use Runtime for
all writes. First-party clients communicate through Runtime APIs.

### Inspect a Runtime operation

Use the operation ID returned by a frozen Runtime HTTP endpoint with
`rsrs --json runtime operation <operation-id>`. Add `--follow` to wait for
completion over SSE. Observation ends after 30 seconds. Run the same command
again to inspect a longer operation. After a disconnect the CLI rechecks the
Runtime instance, reads a new snapshot and resubscribes once. It requires
an existing local bearer and the `sse.operations.v1` capability.
Legacy scoped RPC receipts use `rsrs runtime result --context <original-context>`.

### Send plugin data without command-line arguments

For a new plugin, discover the local Runtime endpoint and call
`GET /v1/health`. Choose transport by capability, not by Runtime version.
When `openapi.v1` is advertised, use the [generated SDKs](../../packages)
and send memory content as UTF-8 JSON in the request body. For example,
`POST /v1/memories` with `{"title":"Migration note","content":"The note body"}`
returns the ID used by `GET /v1/memories/{id}`. Use the existing local bearer
as an authorization header. Do not put it in a URL, log, or command line.
If discovery returns 404 or does not advertise the capability, keep the
supported legacy transport; do not retry a write over a different transport
after an ambiguous response.

For an MCP client, start `rsrs mcp` with fixed startup arguments and send
JSON-RPC frames on stdin, including all tool arguments in `params.arguments`.
Read results from stdout. Clients already configured for Runtime MCP over
loopback can use `POST /mcp` with existing authentication instead. Neither
method requires passing note or query content as process arguments, avoiding
Windows command-line size and quoting limits. For the complete compatibility
rules, see the [Runtime migration playbook](../../contracts/OPENAPI_MIGRATION_PLAYBOOK.md).
