---
name: respire
description: Encrypted local-first AI memory. Use when the user asks to remember, recall, store a decision, or look up prior conclusions. Use the connected Runtime MCP tools.
---

# Respire

Respire is the user's long-term memory store. See [setup](../../README.md)
for the WorkBuddy connection form.

## Hard rules

- Use only the MCP tools advertised by the connected Runtime.
- Keep all memory operations on that connection. Do not invoke shell commands
  or read local profile files to bypass a missing tool or a failed request.
- Never expose the Bearer token in messages, tool arguments, URLs, or connector source files.
- First tool in a turn is `memory_recall`. If it fails, say `recall failed: <cause>` in the first line.

## MCP tools

Use the connected Runtime's advertised schemas as authoritative; availability
depends on its policy. Parameters below are optional unless marked **required**.
Types are strings unless noted; `importance` is `important` or `trivial`.

| Tool | Parameters |
| --- | --- |
| `memory_recall` | **`query`**, `limit` (integer), `type`, `project`, `related` (boolean, default true) |
| `memory_remember` | **`content`**, `title`, `importance`, `parent`, `force` (boolean), `merge_ids` (comma-separated IDs), `supersedes`, `see_also` (string array), `type`, shared metadata below |
| `memory_show` | **`id`** |
| `memory_update` | **`id`**, `title`, `content`, `tags`, `kind`, `importance`, shared metadata below |
| `memory_attach` | **`id`** (child), **`parent`** |
| `memory_list` | `limit` (integer) |
| `memory_tree` | `from`, `outline` (boolean), `depth` (integer) |
| `memory_history` | `id`, `limit` (integer) |
| `memory_diary` | `limit` (integer), `date`, `from`, `to`, `contains` |
| `memory_diary_search` | **`query`** (1–500 characters), `limit` (integer, 1–20), `max_chars` (integer, 512–12000), `mode` (`lexical` or `hybrid`) |
| `memory_diary_fragment` | **`source_id`**, **`fragment_id`**, `neighbors` (integer, 0–1), `max_chars` (integer, 512–12000) |
| `memory_chain` | **`id`**, `depth` (integer) |
| `memory_query_log_mark` | **`ids`** (comma-separated IDs), `good` (boolean) or `bad` (boolean) |
| `memory_forget` | **`id`**; tombstones the entry and propagates through sync |
| `memory_restore` | **`id`** (full ID) |
| `memory_taxonomy` | None |
| `memory_status` | None |
| `memory_prompt` | None; reads the memory workflow |
| `memory_candidates` | **`content`**; finds existing entries before storage |
| `memory_agent_config` | None; reads configuration and effective service mode |
| `memory_retitle` | **`id`**, **`title`** |
| `memory_sync` | None |
| `memory_extract` | `id` (platform), `dry_run` (boolean), `limit` (integer, minimum 0), `since`, `importance`, `parent`, `confirm` (boolean; required to write unless `dry_run=true`) |

Shared metadata for `memory_remember` and `memory_update`: `summary`,
`valid_until`, `review_at`, `source_refs` (array of objects requiring `id`,
`revision`, and boolean `required`), `artifact` (object with optional `path`,
`repo`, `commit`, `purpose`), and boolean flags `clear_summary`,
`clear_source_refs`, `clear_valid_until`, `clear_review_at`, `clear_artifact`.
Merging with `merge_ids` replaces the listed entries with the combined content.

## Connection errors

If MCP tools are unavailable, report that the connector is disconnected and ask
the user to check the running Runtime and WorkBuddy connection form. Stop on
authentication, permission, or scope errors. Before writing, verify connectivity
and authentication through a successful read-only MCP tool call, such as
`memory_recall`. WorkBuddy injects the token into MCP headers; no separate HTTP
health request is required. Use the connection form for the intended Runtime.
Reconnect after a host-side account or space change. If the token expires or is
rotated, update the form.
Do not retry an uncertain write; verify its stored result first.

## How to remember

Before writing, find same-subject candidates with `memory_recall` or
`memory_candidates` and read their full bodies with `memory_show`. Prefer
**update → merge → attach → create**; do not create same-topic siblings or use
`force` to bypass placement. For a new important memory, inspect
`memory_taxonomy`, then search and read real parent candidates with
`memory_show` or `memory_tree`. Pass the selected existing record's real ID as
`parent` to `memory_remember`. If no suitable parent exists, leave placement
pending; never invent a parent or downgrade a reusable fact to diary trivia.

Body uses the cause/action/result three markers. Pass `title`, extracted from the body facts (subject + action + key entity or result, 12–24 chars) — never a bare topic label. Important reusable facts use `importance=important`. Diary trivia uses `importance=trivial`. After `memory_recall`, mark useful hits with `memory_query_log_mark` (`good` or `bad`).

After a successful write, read the entry with `memory_show` to verify the stored
result. Host account setup and cloud synchronization are managed outside this
connector.
