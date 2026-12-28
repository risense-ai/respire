## Why

Users need to read, back up and move their own library without cloud credentials. Today a full memory lives in an encrypted payload while local projections contain only part of it. Storage, admission and sync share a key dependency. This proposal starts at [merged #359](https://github.com/risense-ai/respire/pull/359), commit 410c3cc0668ca59e51dc4dd81ba10db7a62a7ae2.

## Authorization and audit

Planning scope covers this OpenSpec change and the seven milestones, 52 issues and organization Project. Plan approval leaves implementation in Todo. Implementation, product qualification and deployment are separate decisions. The [task graph](tasks.md) records only necessary inputs and gives every step a measurable check and an independent audit. [Evidence rules](acceptance.md) apply across all phases.

## What Changes

- Make structured SQLite fields authoritative for local content. Publish a stable read-only view for external tools. Runtime owns first-party access and all supported writes.
- Allow independent offline spaces, local CRUD, recall, diary and portable backup without Vault or a cloud account. Keep local admission and remote credential custody.
- Encrypt business payloads on the device before every upload. Preserve deployed V1 and V2, existing Vault formats and service for old writers. Require zero server changes.
- **BREAKING** for local files. A converted file exposes complete content to readers with filesystem access. Explain this before conversion and let the owner defer. Keep a verified copy of the original library with its historical encrypted payloads for recovery. Older binaries use separate copies.

## Capabilities

### New Capabilities

- `structured-local-library` defines the SQL surface and independent local lifecycle.
- `device-encrypted-sync` defines client-only conversion and mixed-version protocol invariants.
- `lossless-library-upgrade` defines conversion, recovery and release evidence.

### Modified Capabilities

Existing behavior is documented in docs/subsystems at this baseline. Apply these deltas to those references as each path lands. Retain shipped migrations and all legacy compatibility vectors.

## Impact

Runtime protocol, crypto, storage, app, commands and startup own the change. CLI and Client2 consume capabilities via the Runtime contract and regenerated SDKs. Core continues to accept buffers and callbacks. Preserve existing profiles and credential formats. Exclude direct external SQL writes, new cloud endpoints, credential resets and new export formats.

[Design](design.md) · [Migration](migration.md) · [Acceptance](acceptance.md) · [Work breakdown](tasks.md) · [Project](https://github.com/orgs/risense-ai/projects/5)

This is a proposed transition. The checked-in behavior remains authoritative for shipped versions until the corresponding gates pass.
