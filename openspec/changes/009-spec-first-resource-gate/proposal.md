# Change 009: Mode A Resource-First Spec Gate, Pre-Write Interception, and Feature Inventory Parity

## Why

Existing post-hoc PR alignment checks (`scripts/check-sync-alignment.mjs`) leave four drift gaps:
1. Alignment only runs during GitHub PR CI; local edits and commits to `apps/` are not gated before implementation begins.
2. PR checks inspect only the combined diff rather than verifying that Resource changes (`openspec/`, `contracts/`, `prototypes/`) were committed before `apps/` product edits.
3. Several product directories under `apps/runtime/`, `apps/cli/`, and `apps/client2/` fall outside the original seven narrow path rules, and loose `OR` matching allows test-only edits to bypass spec/prototype updates.
4. No machine-readable requirement and capability ratchet prevents existing user features, views, routes, or CLI commands from being silently dropped during refactors, and `No-Drift: internal-bugfix` waivers lack spec-reference and blast-radius bounds.

## Goals

- Enforce Mode A (Resource-First Commit Ordering): every feature or behavior change touching governed `apps/` product code MUST commit Resource updates (`openspec/`, `contracts/`, `prototypes/`) before any commit edits `apps/` product code.
- Provide a unified, tool-agnostic pre-write and pre-commit gate (`scripts/check-spec-gate.mjs`) wired into repository-managed Git hooks (`.githooks/pre-commit`, `.githooks/pre-push`) and standard pre-tool hook stdin/stdout JSON interception.
- Expand `scripts/check-sync-alignment.mjs` to cover all non-test product code across `apps/{core,runtime,cli,client2}/`, require true Resource artifacts (never test-only substitutes), enforce commit ordering, and bound `No-Drift: internal-bugfix` waivers with mandatory spec references and blast-radius limits.
- Add canonical domain specs (`model-lifecycle`, `desktop-ui`, `cli-and-mcp`, `storage-and-vault`) with stable `REQ-*` IDs and a monotonic `openspec/feature-inventory.json` parity ratchet (`scripts/check-feature-inventory.mjs`) so existing capabilities cannot silently disappear.
- Add `hooks-install`, `spec-check`, `spec-unlock`, and `spec-status` subcommands to `process/scripts/respire-process.mjs`.
