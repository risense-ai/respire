# WorkBuddy Respire connector

MCP connector for [WorkBuddy](https://open.workbuddy.cn/docs/connector), connected
directly to a running Respire Runtime over Streamable HTTP at `/mcp`.

## Setup

1. Prepare and authenticate Runtime on the host before connecting WorkBuddy.
   The connector does not install software, start Runtime, or manage accounts.
2. In WorkBuddy's connection form, set **Runtime MCP URL** to the intended
   Runtime's full `/mcp` URL. The default is `http://127.0.0.1:15169/mcp` for
   WorkBuddy running on the same host. Set the actual serving port if different;
   this connector does not discover endpoints from local files.
3. Enter the **Runtime Bearer token** for that endpoint. For a local instance,
   obtain it securely from the host's `<main_data_dir>/runtime/token` or the
   configured `RSRS_RPC_TOKEN`.
4. Connect and follow the [memory workflow and connection checks](skills/respire/SKILL.md).

WorkBuddy stores form credentials locally and injects the token into the
`Authorization: Bearer ...` header. See [token-schema.json](token-schema.json)
for endpoint requirements. A remote or cloud WorkBuddy session cannot reach a
Runtime through this machine's loopback address.

## Layout

- `connector-meta.json` — MCP connector with user-supplied token authentication
- `mcp.json` — `streamableHttp` URL and authorization header
- `token-schema.json` — endpoint and credential form
- `skills/respire/SKILL.md` — memory workflow and connection failure handling
- `icon.svg`

## Packaging

Package this directory for the WorkBuddy platform. It needs no package
installation, CLI executable, subprocess, or access to local profile files.

When upgrading an existing connection, reconnect using the endpoint and token
form. This connector does not launch the previous stdio service.
