# Working on Respire

Keep changes small, complete, and easy to verify. Solve the user's problem without
adding speculative features or replacing working conventions.

## Start here

- Read [subsystems](docs/subsystems/README.md) for ownership and behavior.
- Follow [code standards](docs/code-standards.md) for implementation and review.
- Follow [contribution policy](docs/contributors.md) before running outside code.
- Read [lessons](LESSONS.md) for known failure patterns.
- Read the local README and any narrower instructions for the component you touch.

## Quickstart

From the repository root, run:

```sh
node scripts/setup.mjs
# Alternative: make setup
make check
# Cross-platform verification, including Windows without make:
node scripts/verify.mjs
```

Use [CONTRIBUTING.md](CONTRIBUTING.md) for clone, worktree, and component test steps.
Setup prepares the working copy; it does not prove that a change works.
Run the relevant component tests and exercise the changed behavior.

## Scope and communication

- Confirm the goal, affected paths, and acceptance cases before a large change.
- Inspect the worktree first and preserve unrelated edits.
- Follow the request through callers, contracts, UI, tests, fixtures, and docs.
- Inspect sibling branches and callers when fixing a shared failure pattern.
- Treat failed or unreadable state as unknown; fail closed instead of assuming empty.
- Report commands, observed results, and untested cases honestly.
- Do not commit, publish, change credentials, or expand scope without authorization.

## Language and size

- Write source, comments, docs, scripts, commits, Issues, and PRs in English.
- Localized product strings belong only in dedicated i18n resources and fixtures.
- Keep source files at or below 600 lines; split responsibilities instead of raising limits.
- Respect existing UI budgets and keep text readable at supported window sizes.
- Never use `.unwrap()` or `.expect()` in non-test Rust.
- Reuse existing helpers and dependencies; avoid wrappers with no present need.

## Four independent applications

| Application | Owns | Boundary |
| --- | --- | --- |
| `apps/core` | In-memory inference, retrieval, ranking, classification, and FFI | Accept buffers and callbacks; no production filesystem, SQLite, keyring, HTTP, or network I/O. |
| `apps/runtime` | Authoritative state, SQLite, models, account/space transactions, HTTP and SSE | No secondary CLI parser, interactive prompts, IDE injection, or unpreemptable background write locks. |
| `apps/cli` | CLI, TUI, MCP stdio, IDE integration, autostart, Runtime install and supervision | Never import Runtime, Core, storage, core-sdk, app, axum, or tiny_http. |
| `apps/client2` | Wails shell, tray, OS proxy/keyring bridge, WebUI, API client | No SQLite drivers, duplicated account/space/model state machines, or cli.exec argument tables. |

- Keep app manifests independent; never join the Rust apps in a root Cargo workspace.
- Runtime HTTP/SSE uses [OpenAPI](contracts/runtime-api/openapi.yaml).
- Core FFI uses the [Core ABI](contracts/core-abi/README.md).
- Regenerate `packages/runtime-sdk-*` from contracts; do not hand-edit generated DTOs.
- Land contract, generated SDK, and affected client/server changes together.
- Select behavior through health capabilities, never Runtime version comparisons.
- Preserve public CLI flags, JSON envelopes, MCP tools, and legacy RPC compatibility.
- Send large payloads over local HTTP or MCP stdio, never Windows command arguments.
- Downloads, configuration, and online uninstall must not stop a serving Runtime
  or leave a `Paused` sentinel.

## SQLite and profile compatibility

The [structured local SQLite plan](openspec/changes/adopt-plaintext-local-sqlite/proposal.md)
governs Preview development from #359. Apply the rules below to shipped formats.
Runtime owns structured plaintext and all supported writes. External SQL readers
use the read-only `memory_entries` view. Local CRUD, recall and diary require
neither cloud identity nor Vault keys. Only explicit binding permits sync.
Seal business content on-device using existing V1/V2 formats. Preserve legacy
key access for conversion and keep the server unchanged.
For the candidate, preserve legacy evidence and sync behavior through the
[migration gates](openspec/changes/adopt-plaintext-local-sqlite/migration.md).
Keep conversion isolated from live profiles pending the M26 release decision.

- Only Runtime opens SQLite; CLI and Client2 must not read `.db` files directly.
- Preserve authoritative columns, keys, ciphertext, nonces, and synchronization triggers.
- This includes memories, memory_chunks, meta, sync_*, review_history, access_grants,
  query_log, query_feedback, skill_runs, entry_audit, recall_pairs, and core_artifacts.
- Extend schemas with idempotent additive columns/defaults or new tables.
- Rebuild only derived retrieval_* and diary_* caches.
- Before legacy migration, publish an atomic `<db>.bak-pre-v<N>-<ts>` SQLite Online Backup.
- Run migration and `PRAGMA quick_check` in one transaction; roll back on failure.
- Inspect columns and triggers for unversioned 1.x databases (`user_version = 0`).
- Advance versions monotonically, preserve shipped migrations, and reject newer schemas.
- Verify lossless upgrade, recall, sync_outbox preservation, and idempotent restart
  using sanitized fixtures in `test-cases/fixtures/db/`.
- Preserve `~/.rsrs/`, `RSRS_DATA_DIR`, `accounts/<name>/`, `session.json`,
  `client.json`, diary caches, and `lock.db`.

## Vault and credentials

- Preserve Vault v1 legacy derivation plus Account Secret, v2 PBKDF2-SHA256 at 210k,
  v3 PBKDF2 plus Secret Key, and v4 18-byte `A3-...` entropy with HKDF.
- Preserve onememory:kek:v4, rsrs:kek:v4, onememory:kek:v1, rsrs:kek:v1,
  rsrs:data:v1, rsrs:embedding:v1, onememory:auth-salt:v1, and rsrs:auth-salt:v1.
- Preserve PBKDF2-SHA256 auth hashing at 100k, AES-256-GCM with 12-byte nonces,
  unmarked legacy ciphertext, and `rsrs:v1:` envelopes.
- Preserve keyring service `rsrs`, `keyring_account` aliases, `--super`,
  and `rsrs keys-export`. Never store plaintext credentials in `session.json`.
- Keep tokens, keys, user libraries, and machine credential stores out of test fixtures.

## Worktrees and completion

- Use a feature branch in `../.worktrees/<task>/respire`; keep the main clone clean.
- Keep each commit focused on one goal, with verification in its body.
- Run `make check`, relevant tests, and `git diff --check` before requesting review.
- Every UI feature or interaction change must add or update a dedicated Playwright E2E test in `apps/client2/scripts/run-frontend-ci.mjs` and attach bilingual (`en` and `zh`) screenshots before requesting merge.
- Every cross-component or Runtime-facing feature must run a real-binary end-to-end test in an isolated profile (never touching the live user data directory) and report exact observed output before requesting merge.
- Use a fresh read-only reviewer for final verification; do not self-approve.
- Record recurring defects in LESSONS.md and promote repeated patterns into guard tests.
- Preserve [LICENSE](LICENSE), [commercial terms](COMMERCIAL-LICENSE.md), and third-party notices.
