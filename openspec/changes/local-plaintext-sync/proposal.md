# Plaintext local SQLite with encrypted sync

## Why

Owners need full local memories without a cloud login or decryption key. Today local reads depend on ciphertext, and the same ciphertext also drives edit checks, retrieval freshness and upload capture. Removing it from reads alone can lose queued edits or leave stale results.

## What Changes

- Extend the existing memories table for readable, structured records. Keep Runtime as the application writer. Support ordinary read-only SQLite access by owners and agents.
- Preserve each queued change in the local transaction. Encrypt only at the client sync boundary using existing keys and envelopes. Keep encrypted protocol material needed for retries, history and recovery.
- Make cloud sign-in optional. Upgrade legacy databases, spaces and backups through a verified, reversible conversion.

## Impact

Runtime storage, app and commands, necessary CLI and Client2 entry points, existing tests and user documentation. Zero cloud code, cloud schema, API, algorithm or wire format changes. Keep Core algorithms and dependencies intact. Exclude unrelated fixes, direct third-party SQL writes, new queues and new framework layers.

## Delivery

Preview only. #461 is retired. Start each change from current Preview (reset baseline 257198f1). #469 → storage and business slices (#454) → verified activation (#454 + #456) → offline identity and consent (#455) → real clients (#457). Keep #462 frozen as reference. [Six stages](tasks.md) · [Design and rollback](design.md) · [Milestone](https://github.com/risense-ai/respire/milestone/28) · [Project](https://github.com/orgs/risense-ai/projects/6). Baseline [main 58f03bf9](https://github.com/risense-ai/respire/commit/58f03bf97a91bb5b8d081aa1a535f38fe4176dca). Target Preview only. No production data, release, main or Develop integration.
