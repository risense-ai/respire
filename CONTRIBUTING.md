# Contributing to Respire

Contributions should solve one clear problem and leave evidence that the result
works. Read [AGENTS.md](AGENTS.md), [code standards](docs/code-standards.md),
[contribution policy](docs/contributors.md), and [LESSONS.md](LESSONS.md) first.

## Clone, isolate, and set up

Install Git and Node.js 22 or later, then clone a trusted repository:

```sh
git clone https://github.com/risense-ai/respire.git
cd respire
git worktree add -b fix/example ../.worktrees/example/respire HEAD
cd ../.worktrees/example/respire
node scripts/setup.mjs
# Alternative: make setup
make check
```

Use `../.worktrees/<task>/respire` with your own branch. Inspect `git status`
before editing, and preserve other people's changes. Agents follow the same
workflow and must report untested behavior without claiming acceptance.
Before running an external contribution, apply the five safety checks in
[contribution policy](docs/contributors.md).

## Choose the component

| Component | Work and prerequisites |
| --- | --- |
| [Core](apps/core/README.md) | Rust and native inference prerequisites; pure in-memory algorithms and FFI. |
| [Runtime](apps/runtime/README.md) | Rust and native dependencies; state, storage, models, HTTP and SSE. |
| [CLI](apps/cli/README.md) | Rust; commands, TUI, MCP, IDE integration, Runtime supervision. |
| [Client2](apps/client2/README.md) | Go, Wails and frontend tools; desktop shell and WebUI. |

Consult [subsystem documentation](docs/subsystems/README.md) for the affected
behavior. Keep application manifests isolated. Change canonical
[contracts](contracts/README.md) and regenerate affected
[SDKs](packages/README.md) when an interface changes.

## Implement and test

Write down the goal, exact success and failure cases, and affected callers.
Follow the whole path through state, APIs, clients, fixtures, and documentation.
Do not add unrelated cleanup or speculative abstractions.

Run `make check` from the root and relevant component tests, for example:

```sh
make test-core
make test-runtime
make test-cli
```

For Client2, run `make test-client2` and `make test-ui` from the root; consult
its README for native prerequisites. Run only the suites relevant to the change; coordinate
one full suite at a time per machine. Setup or unavailable dependencies are
prerequisites to resolve, not reasons to report a passing test.

For a bug fix, show the regression test failing with the fix reverted, then
passing with the fix restored. Use sanitized, local fixtures and temporary
`HOME`/`RSRS_DATA_DIR` profiles. Tests must not contact live services or alter
real credentials. Stop owned child processes and threads before cleanup.
See [acceptance scenarios](test-cases/README.md) for integration coverage.

## Prepare the pull request

- Keep one goal per commit and use a Conventional Commit subject.
- Include exact verification commands and outcomes in the commit body.
- Explain the problem, resulting behavior, affected contracts, and remaining risks.
- Provide failure-path evidence and screenshots for UI behavior where relevant.
- Update docs and record recurring lessons; use the PR template.
- Run `node scripts/verify.mjs --pre-push` (or `make pre-push`) locally before pushing to run `check-guardrails.mjs`, `check-line-ratchet.mjs`, and `check-rust-panic.mjs` against `origin/main`.
- Bundle version bumps with the final feature PR where practical to avoid extra CI round-trips.
- Run `git diff --check` and inspect the final diff for accidental scope changes.
- Request independent review and credit actual contributors with Co-authored-by.
- Merge only the reviewed head; follow the exact-head discipline in code standards.

## Security and license

Report vulnerabilities privately through the repository's Security tab. Never
post tokens, secrets, private profiles, or unsanitized logs. Preserve Vault and
SQLite compatibility, use synthetic data, and fail closed on unreadable state.

Contributions are subject to [LICENSE](LICENSE) and
[commercial licensing](COMMERCIAL-LICENSE.md). Preserve attribution and
third-party notices; repository access does not grant commercial-use permission.
