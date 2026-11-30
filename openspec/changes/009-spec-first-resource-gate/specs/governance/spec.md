# Delta Specification: Mode A Resource-First Spec Gate & Feature Inventory Parity (Change 009)

## ADDED Requirements

### Requirement: Mode A Resource-First Commit Ordering
Every non-waived branch modifying governed product code under `apps/` MUST commit its governing Resource updates (`openspec/` domain specs matching the target surface or a change `proposal.md`/`design.md` declaring `Surfaces:`, `contracts/`, or `prototypes/`) in an earlier commit than the first commit modifying `apps/` product code for that surface. A single commit that introduces a surface's initial Resource edit together with its `apps/` product edits MUST fail closed.

#### Scenario: Product code committed before or together with initial Resource edits
- **GIVEN** a feature branch branched from `main` with no prior Resource commit
- **WHEN** a commit stages `apps/runtime/runtime/src/main.rs` alone or together with `openspec/specs/model-lifecycle/spec.md`
- **THEN** `scripts/check-spec-gate.mjs --staged` and `scripts/check-sync-alignment.mjs` MUST exit non-zero and require committing Resource updates first.

### Requirement: Pre-Write Tool Gate and Repository Git Hooks
The repository MUST provide a tool-agnostic pre-write and pre-commit gate (`scripts/check-spec-gate.mjs`) together with `.githooks/pre-commit`, `.githooks/pre-push`, and `respire-process.mjs` commands (`hooks-install`, `spec-check`, `spec-unlock`, `spec-status`). Before any governed `apps/` product file is edited or committed, the branch MUST either hold a clean prior Resource commit covering that surface or hold a valid worktree-local bugfix unlock receipt bound to an existing spec requirement ID.

#### Scenario: Pre-write hook blocks unverified edit to product code
- **GIVEN** an active worktree branch with no committed Resource update and no valid bugfix unlock receipt
- **WHEN** a pre-write hook invokes `node scripts/check-spec-gate.mjs --hook-stdin` for a target path under `apps/client2/internal/desktop/frontend/pages/models.js`
- **THEN** the gate MUST output `{"decision":"deny",...}` directing the caller to inspect and commit Resource changes or run `spec-unlock --bugfix`.

#### Scenario: Unverifiable write targets, symlinks, and shell tools fail closed while verified non-product file edits pass
- **GIVEN** an active worktree branch without prior Resource commits
- **WHEN** `--hook-stdin` receives a write-capable file/MCP tool with unverifiable or >16-deep arguments, >512 target paths, a relative-path payload whose `cwd` is outside repository root, a real `apps/` directory or repo-root target, a symlink resolving into `apps/`, or an arbitrary shell tool (`Bash`, `execute_shell_command`, etc.)
- **THEN** the gate MUST fail closed with `{"decision":"deny",...}` (relying on `.githooks/pre-commit`, `.githooks/pre-push`, and CI for deterministic enforcement of shell-driven edits), while built-in non-MCP read-only tools (`read_file`, `web_fetch`, `Glob`, `Grep`, `Read`, `LS`) and verified non-product file writes (`apps/runtime/LICENSE`, unit tests, i18n files, `openspec/`, `scripts/`, or real external files) MUST return `{"decision":"allow"}`, and `Task`/subagent runners, unenumerated MCP tools, and shell tools MUST fail closed with `{"decision":"deny",...}`.

### Requirement: Full-Surface Coverage and Bounded Internal-Bugfix Waivers
`scripts/check-sync-alignment.mjs` SHALL cover all non-test product source files across `apps/core/`, `apps/runtime/`, `apps/cli/`, and `apps/client2/`, SHALL NOT allow test-only changes to satisfy spec or prototype requirements, and SHALL require `client2-ui` changes to update both `prototypes/` and `openspec/` (or `prototypes/UI_PREVIEW_SPEC.md`). `No-Drift: internal-bugfix (<reason>)` waivers MUST cite an existing canonical spec or `REQ-*`/`L-*` anchor, MUST NOT add or delete product files, and MUST touch at most 5 non-test product files.

#### Scenario: Bugfix waiver without spec anchor or exceeding file cap fails closed
- **GIVEN** a PR modifying six non-test product files or omitting a `REQ-*`/`L-*`/`openspec/specs/` reference inside `No-Drift: internal-bugfix (...)`
- **WHEN** `scripts/check-sync-alignment.mjs` evaluates the PR
- **THEN** the check MUST fail with an explicit violation message.

### Requirement: Feature Inventory Parity Ratchet
The repository MUST maintain `openspec/feature-inventory.json` and enforce it via `scripts/check-feature-inventory.mjs` in local `pre-push` and CI `guardrails`. Every canonical `REQ-*` requirement across `openspec/specs/*/spec.md`, all 16 Client2 views, core black-box scenarios, CLI baseline inventory, and the OpenAPI route floor MUST remain intact; removing any inventoried requirement or capability MUST fail CI unless explicitly declared under `## REMOVED Requirements` in OpenSpec.

#### Scenario: Silent removal of a requirement or view fails CI
- **GIVEN** a PR removes an inventoried `REQ-*` ID, Client2 view, scenario file, or OpenAPI route without a matching `## REMOVED Requirements` OpenSpec delta
- **WHEN** `node scripts/check-feature-inventory.mjs --base <base-sha>` runs
- **THEN** the check MUST fail closed and list every missing requirement or capability.
