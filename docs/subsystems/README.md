# Subsystem references

Use these living references to find the owner of a behavior, follow its execution
path, and choose verification before editing. They describe the current product
and its compatibility obligations, not a backlog or a record of completed work.
The organization follows [Magpie's subsystem reference guide](https://github.com/yetone/magpie/blob/main/docs/subsystems/README.md).

| Subsystem | Reference and scope |
| --- | --- |
| Runtime HTTP and LAN | [HTTP, SSE, authentication, and the legacy RPC boundary](runtime-http-and-lan.md) |
| Storage and Vault | [Database authority, migration, encryption, and credential custody](storage-and-vault.md) |
| Core and models | [In-memory computation, model assets, probes, and shadow switching](core-and-models.md) |
| CLI and MCP | [Commands, TUI, stdio tools, discovery, and Runtime supervision](cli-and-mcp.md) |
| Client2 GUI | [Desktop host, 16 views, model progress, and visual behavior](client2-gui.md) |
| Contracts and SDKs | [OpenAPI, Core ABI, generated clients, and cross-component verification](contracts-and-sdks.md) |

The owning references connect product requirements to code-level guard tests.
Use `make check` for repository checks and
[route parity](../../apps/runtime/scripts/test-v1-route-parity.mjs) for HTTP coverage.
The [Client2 guards](../../apps/client2/guards_test.go),
[Runtime guards](../../apps/runtime/crates/commands/src/guard_tests.rs), and
[CLI guards](../../apps/cli/cli/tests/guard_invariants.rs) enforce component boundaries.
A linked test identifies where to verify a claim; its presence does not mean it passed.

## Maintain a reference

Edit the owning page in the same PR as a change to an interface, responsibility,
state transition, compatibility guarantee, failure response, or execution path.
If only implementation structure changes, first check whether the existing
description and links remain accurate; do not add prose solely to record activity.

Give each behavior one home and cross-link related subsystems. Prefer relative
file links and exact symbol or test names over copied code and source line numbers.
Describe inputs, ownership, state, and observable results that a signature does
not explain. Keep each Markdown file at or below 350 lines.

When adding a requirement, update its heading and relevant code-level tests together. When
moving code, repair the reference links and proof paths. Preserve the existing
requirement IDs unless an explicitly reviewed product change retires them.
Keep current behavior separate from proposals in Issues and PRs. If implementation
and a contract disagree, state the discrepancy and its evidence rather than
silently rewriting the intended guarantee or claiming that it is implemented.

## Describe a PR's semantic changes

For each affected subsystem, name the triggering input or user action and explain
what happens before and after the change. Include effects on stored data,
interfaces, state transitions, compatibility, and errors where applicable.
Link the owning reference, implementation, and actual verification output.

For example, a change to LAN admission should explain which peer and credential
combination changes, which routes it affects, and which rejection test exercises
that combination. A restructuring-only PR should say which behavior is preserved.
An author's description is a claim for review, not independent acceptance evidence.

## Review a change

1. Find the owning reference and follow the complete request or event path across
   components, including callers outside the diff.
2. Compare the base and proposed implementations against the stated behavior,
   especially persistence, cancellation, identity changes, and error paths.
3. Check requirement headings, code-level guard tests, contracts, and source links for
   consistency. A count floor alone cannot prove feature compatibility.
4. Match each verification claim to its command, environment, and observed result.
   Record unavailable checks as `UNTESTED` with the reason. Distinguish mocks from
   compiled services, native desktop runs, and real model inference.

Documentation explains what reviewers must check. Product behavior still needs
tests or runtime evidence. Use a separate read-only verifier for final review.

## Local reference checks

Run from the repository root:

```powershell
make check
node apps/runtime/scripts/test-v1-route-parity.mjs
```

For behavior changes, also run the owning page's component checks. Review the
target diff and keep unrelated worktree changes intact.

## Isolated development stack

`make dev` builds and starts Runtime on loopback port 17169 with data under
the system temporary directory's `respire-dev-stack` folder. `make dev-stack`
also builds and starts Client2 after Runtime health responds. Rust and the
native Runtime dependencies are required; Client2 also needs Go, its generated
SDK, and the platform's desktop dependencies.

Use `node scripts/dev-stack.mjs --dry-run` to inspect the plan without creating
files or starting processes. Override isolation with `--port <n>` and
`--data-dir <dir>`; port 15169, invalid ports, and directories overlapping
`~/.rsrs` or the inherited `RSRS_DATA_DIR` are refused, including filesystem aliases.
The launcher supplies isolated home/config directories and removes inherited
`RSRS_*` settings before starting services. SIGINT or SIGTERM stops owned process
trees; temporary profile data remains for inspection and reuse.
