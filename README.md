# Respire

Respire provides local memory, retrieval, and model services through a Runtime,
a command-line client, and a desktop client. This repository holds the four
applications, their contracts, generated SDKs, and compatibility fixtures.

## Get started

Install Git and Node.js 22 or later. Component builds also require the Rust or
Go toolchain and native dependencies described in the component README.

```sh
git clone https://github.com/risense-ai/respire.git
cd respire
node scripts/setup.mjs
# Alternative: make setup
make check
```

Then run the tests for the component you plan to change. For example:

```sh
make test-cli
```

Run setup from a trusted working copy. Read [contribution safety](docs/contributors.md)
before executing code from an external pull request. See
[CONTRIBUTING.md](CONTRIBUTING.md) for the worktree workflow and other test commands.

## Repository map

| Path | Responsibility |
| --- | --- |
| [apps/core](apps/core/README.md) | In-memory inference, retrieval, ranking, and Core FFI; no production I/O. |
| [apps/runtime](apps/runtime/README.md) | Authoritative state, SQLite, models, and HTTP/SSE services. |
| [apps/cli](apps/cli/README.md) | CLI, TUI, MCP stdio, IDE integration, and Runtime supervision. |
| [apps/client2](apps/client2/README.md) | Wails desktop shell, tray, OS bridges, and WebUI. |
| [contracts](contracts/README.md) | Canonical Runtime OpenAPI and Core ABI. |
| [packages](packages/README.md) | Generated Runtime SDKs. |
| [docs/subsystems](docs/subsystems/README.md) | Subsystem behavior and ownership. |
| [test-cases](test-cases/README.md) | Acceptance scenarios and sanitized compatibility fixtures. |
| [prototypes](prototypes/) | UI references and local mock services. |
| [scripts](scripts/) | Setup, checks, and build tools. |

Each app has an independent build manifest. Clients use Runtime APIs instead of
opening its database or duplicating its business state.

## For humans and agents

Start with [AGENTS.md](AGENTS.md), [code standards](docs/code-standards.md), and
[LESSONS.md](LESSONS.md). Agree on one concrete goal, work in an isolated worktree,
and verify the entire changed path. Keep repository prose and code in English;
localized UI strings belong in dedicated translation resources.

## Security

Never include credentials, tokens, private libraries, or machine keyring contents
in Issues, logs, or fixtures. Use synthetic profiles for testing. Report suspected
vulnerabilities privately through the repository's Security tab; do not publish
exploit details or sensitive data in a public Issue. Review outside code before
running its setup, tests, or workflows.

## License

First-party source and documentation use the
[Respire Noncommercial License 1.0](LICENSE). Personal noncommercial use and
self-hosting are permitted. Commercial use, including internal business deployment,
requires a separate prior written license; see
[commercial licensing](COMMERCIAL-LICENSE.md). Preserve third-party licenses
and attribution notices.
