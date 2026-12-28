# #363 old-only sync on Windows x64

Use the isolated server and PostgreSQL configuration in [server evidence](server-equivalence.md).
Run Node 26.13.0 with the SHA-256-checked Windows x64 executables in
[the inventory](legacy-releases.csv). Supply absolute paths and a dedicated
loopback port. A fourth argument selects monolithic CLI mode.

~~~text
node test-cases/fixtures/db/sync-359.mjs CLI_PATH 18363 MODEL_DIR
node test-cases/fixtures/db/sync-359.mjs RUNTIME_PATH 18363
~~~

The CLI requires an offline model. Check tokenizer.json and the named ONNX
file against the upstream installer at the linked revision before execution.

| Release | Model repository and revision | Result on 2026-12-28 |
| --- | --- | --- |
| v1.0.6-dev.37036634228 and v1.0.7 | [Xenova/bge-base-zh-v1.5](https://github.com/risense-ai/respire-cli/blob/ea5015df651dd0bcc225b6176f2d343e061b4479/cli/src/model_install.rs#L18-L23) 71e50dc531959f9e04ebf190ea25b00261a0a186, onnx/model.onnx | 3/3 each |
| v1.0.10-dev.4 | [Xenova/bge-m3](https://github.com/risense-ai/respire-cli/blob/08e57d648248f7d79f9d711bd4315471be2c39c7/cli/src/model_install.rs#L18-L23) 4de13258303883538bd53b696b452bf8099f0858, onnx/model_fp16.onnx | 3/3 |
| runtime-v2.0.4 and runtime-v2.0.5-dev.1 | None | 3/3 each |

Each route uses a fresh synthetic account and two independent homes. CLI
uses direct commands with a synthetic Vault v3 fixture, explicit login
placeholder and dedicated port. Discard initial standalone v4 experiments
because native lookup precedes the environment override. Runtime uses
synthetic Vault v4. CLI creates three rows and verifies the original parent before replacing it.
Runtime assigns a first parent. Both read a marker beyond character 500,
edit the title and parent on the second device, verify the
exact content on the first, delete there and check absence on the second.
The relay rejects the byte marker in requests. V2 uses the normal server.
V1 modes inject missing capabilities and optionally a missing batch endpoint.
All successful replies come from the same unchanged server. Retry from new
profiles on any failure. Deployed parity, mixed clients, login and full sink
inspection remain open.
