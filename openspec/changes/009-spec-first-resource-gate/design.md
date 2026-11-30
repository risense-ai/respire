# Design: Mode A Resource-First Gate & Feature Inventory Parity (Change 009)

## 1. Shared Surface Classification (`scripts/sync-surfaces.mjs` & `scripts/spec-gate-git.mjs`)

Centralize governed path rules and explicit Resource-to-surface predicates in `scripts/sync-surfaces.mjs` (with git history, commit-ref caches, and unlock receipt helpers separated into `scripts/spec-gate-git.mjs` to keep every script under 600 lines) so pre-write hooks, `pre-commit`, `pre-push`, and CI evaluate identical logic:

- **Resource Truth files**: canonical specs (`openspec/specs/<domain>/spec.md`), active Change specs (`openspec/changes/<id>/specs/<domain>/spec.md`), cross-surface Change declarations (`openspec/changes/<id>/{proposal,design}.md` with explicit `Surfaces: <id,...>`), `openspec/feature-inventory.json`, OpenAPI contract and fixtures (`contracts/runtime-api/openapi.yaml`, `contracts/runtime-api/fixtures/`), Core ABI (`contracts/core-abi/`), and Client2 prototypes (`prototypes/{pages,tokens,mock-api}/`, `prototypes/UI_PREVIEW_SPEC.md`).
- **Full product coverage**: every non-test source file under `apps/{core,runtime,cli,client2}/` maps to a governed surface (`runtime-http`, `model-catalog`, `runtime-storage`, `runtime-core`, `cli-surface`, `core-engine`, `client2-ui`, `client2-host`, or catch-all `apps-product`). Unit tests, docs, build scripts, vendor code, and i18n locale bundles remain ungated so fail-first tests and translations are never obstructed.
- **Explicit domain-to-surface matching**: `test-cases/` alone never satisfies a Resource requirement, and unrelated OpenSpec domain specs no longer satisfy other surfaces unless `Surfaces:` is explicitly declared in the Change proposal/design. `client2-ui` requires both `prototypes/` and a governing `desktop-ui`/`prototypes-and-e2e` spec (or `prototypes/UI_PREVIEW_SPEC.md`); other product surfaces require their governing OpenSpec domain(s) or `contracts/` updates (with `test-cases/fixtures/{db,crypto}/` accepted for storage/crypto).

## 2. Mode A Commit Ordering & Bounded Bugfix Waiver (`scripts/check-sync-alignment.mjs`)

- When checking a Git commit range (`--base <sha> --head <sha>`), inspect commits chronologically (`git rev-list --reverse <merge-base>..<head>`).
- For non-waived branches touching governed `apps/` product code:
  1. At least one Resource Truth commit MUST exist on the branch.
  2. The first Resource commit MUST strictly precede the first `apps/` product commit; a commit that introduces the branch's first Resource edit and `apps/` edits together is rejected.
- `No-Drift: internal-bugfix (<reason>)` waivers remain available only when specs, contracts, and prototypes truly need no edits, and now MUST:
  1. Cite an existing requirement or canonical spec anchor (`REQ-[A-Z]+-\d{3}`, `L-\d{3}`, or `openspec/specs/<domain>/spec.md`);
  2. Touch at most 5 non-test product files with zero newly added or deleted product files;
  3. Include a non-deleted fail-first regression test and zero governance file modifications.

## 3. Pre-Write & Pre-Commit Gate (`scripts/check-spec-gate.mjs` + `.githooks/`)

- **Direct `main`/`master` protection**: deny product edits and commits on `main`/`master`.
- **Pre-write hook mode (`--hook-stdin`)**: tool-agnostic JSON stdin/stdout protocol (`{"decision":"allow"|"deny","reason":"..."}`) scoped to **structured, path-addressable file-edit and MCP tools**. Read-only tools return `allow` without spawning Git. For all other tools, the gate resolves repository root via `git rev-parse --show-toplevel` and rejects relative-path payloads whose `cwd` lies outside it (while allowing absolute-path file edits from a parent multi-repo workspace). Verified non-product file targets (Resource files, unit tests, docs, scripts, i18n/locales, dotless files such as `LICENSE`/`Dockerfile`, and real non-repo files) return `allow`. Unverifiable or over-deep (> 16 levels) arguments, oversized target lists (> 512 paths), symlinks resolving into governed `apps/` paths, and real `apps/` directory or repo-root targets fail closed with `deny`. Arbitrary shell execution tools (`Bash`, `sh`, `run_command`, `execute_shell_command`, etc.) are NOT statically parsed and fail closed unconditionally if passed to `--hook-stdin`; pre-write matchers MUST target file/MCP tools only, while `.githooks/pre-commit`, `.githooks/pre-push`, and CI `--ci-range` provide deterministic Mode A enforcement for all disk changes regardless of how they were written. Governed `apps/` product files return `allow` only when either:
  1. The current feature branch already has a clean committed Resource commit covering the target surface(s) with no uncommitted dirty Resource edits pending, OR
  2. A valid worktree-local bugfix unlock receipt exists in `<git-dir>/respire-spec-gate.json` matching current branch, `merge-base`, an existing `REQ-*`/spec/lesson reference, and the 5-file blast-radius cap.
- **Git hooks**: `.githooks/pre-commit` runs `node scripts/check-spec-gate.mjs --staged`; `.githooks/pre-push` runs `check-guardrails.mjs`, `validate-openspec.mjs`, `check-feature-inventory.mjs`, and `check-sync-alignment.mjs`.

## 4. Feature Inventory Parity Ratchet (`openspec/feature-inventory.json` + `scripts/check-feature-inventory.mjs`)

- Registers canonical `REQ-*` IDs, their defining spec files, verification proof files, all 16 Client2 views, core black-box scenarios, OpenAPI minimum route count (46) with empty reviewed route gaps, and CLI help inventory baseline.
- Validates bidirectional `REQ-*` coverage across `openspec/specs/*/spec.md` and `openspec/feature-inventory.json`.
- With `--base <sha>`, blocks removing any `REQ-*`, Client2 view, scenario, CLI baseline command, or lowering `min_openapi_routes` unless a corresponding `## REMOVED Requirements` section documents the removal in OpenSpec.
