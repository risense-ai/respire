## Summary

- **Linked Issue / Change**: `Fixes <owner/repo>#...` (Change: `00X-...`)
- **Milestone Attached**: `MX: ...` (PR MUST share the Issue's Milestone)
- **Affected Component(s)**: `core` / `runtime` / `cli` / `client2` / `contracts` / `resources`

## Before / After Behavior

- **Before**:
- **After**:

## Contract, Guardrail & Scope Checklist

- [ ] Strictly English-only outside dedicated UI i18n files (Zero-CJK CI clean)
- [ ] No forbidden dependencies, no cross-`apps/*` imports, no new file `> 600` lines
- [ ] Strictly scoped to the linked Change or bugfix card (all sibling branches audited, reads fail closed)

## Monorepo No-Drift & Mode A Resource-First Checklist

Include all applicable updates in this PR and commit Resource changes BEFORE product code under `apps/`. Mark inapplicable items with a reason.

- [ ] Resource updates (`openspec/`, `contracts/`, `prototypes/`) were committed BEFORE any commit modifying `apps/` product code (Mode A).
- [ ] `openspec/` specs and `openspec/feature-inventory.json` cover changes to behavior, contracts, the catalog, the UI, or the CLI with zero silent feature removals.
- [ ] `contracts/` reflects contract changes, including `contracts/runtime-api/openapi.yaml` and regenerated `packages/runtime-sdk-*` for Runtime API changes.
- [ ] `prototypes/` reflects Client2 UI changes alongside `openspec/` (or `prototypes/UI_PREVIEW_SPEC.md`) and the PR UI preview matches.
- [ ] `test-cases/` covers changed behavior. Bugfixes include a fail-first regression test with failure and pass evidence.
- [ ] `LESSONS.md` records non-trivial or recurring internal bugfixes.

<!-- For a pure internal bugfix (<= 5 modified product files, zero added/deleted product files) that leaves specs, contracts, and UI unchanged, add a line to the PR description.
Start the line with `No-Drift:` and follow it with `internal-bugfix (REQ-XXX-000: <reason>)` citing an existing REQ-*, L-*, or openspec/specs/<domain>/spec.md anchor on the same line.
Replace the placeholder with a real anchor and reason of at least five characters and omit the backticks.
-->

## Verification Evidence

Paste exact commands executed and observed outputs (mark unrun environments honestly as `UNTESTED`):

```text
<command & output>
```
