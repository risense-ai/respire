# Tasks: Change 009 — Mode A Resource-First Gate & Feature Inventory Parity

## Phase 1: Resource Specifications & Feature Inventory (Commit First)

- [x] Author Change `009` OpenSpec package (`proposal.md`, `design.md`, `tasks.md`, `specs/governance/spec.md`).
- [x] Update canonical `openspec/specs/governance/spec.md` and add canonical domain specs (`model-lifecycle`, `desktop-ui`, `cli-and-mcp`, `storage-and-vault`) with stable `REQ-*` IDs.
- [x] Add `openspec/feature-inventory.json` mapping `REQ-*` IDs, 16 Client2 views, core scenarios, OpenAPI route floor, and CLI inventory.
- [x] Update `AGENTS.md`, `openspec/ROADMAP.md`, `openspec/specs/README.md`, `openspec/AGENT_EXECUTION_GUIDE.md`, `openspec/FEATURE_LIFECYCLE.md`, `process/CI_AND_QUALITY_GATES.md`, `process/roles/implementer.md`, `process/roles/verifier.md`, and PR templates.

## Phase 2: Gate Engine, Git Hooks, Process CLI, CI, and Tests

- [x] Implement shared surface classifier `scripts/sync-surfaces.mjs`.
- [x] Upgrade `scripts/check-sync-alignment.mjs` and `scripts/check-sync-alignment.test.mjs` for full `apps/` coverage, strict Resource matching, Mode A commit ordering, and bounded bugfix waivers.
- [x] Implement `scripts/check-spec-gate.mjs` and `scripts/check-spec-gate.test.mjs` supporting `--staged`, `--files`, and `--hook-stdin`.
- [x] Implement `scripts/check-feature-inventory.mjs` and `scripts/check-feature-inventory.test.mjs` with bidirectional `REQ-*` verification and `--base` removal ratchet.
- [x] Add `.githooks/pre-commit` and `.githooks/pre-push` plus `hooks-install`, `spec-check`, `spec-unlock`, and `spec-status` in `process/scripts/lib/spec-gate.mjs` and `process/scripts/respire-process.mjs`.
- [x] Wire new tests and `check-feature-inventory.mjs` into `.github/workflows/ci.yml` while keeping workflow count `<= 5` and all actions SHA-pinned.
- [x] Verify all unit tests, `validate-openspec.mjs`, `check-guardrails.mjs`, `check-feature-inventory.mjs`, and `check-sync-alignment.mjs` pass cleanly.
