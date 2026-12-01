# Governance, OpenSpec Workflow & Language Policy

## Requirements

### Requirement: Spec-First Change Gate
Every new feature, interface modification, architectural refactor, or UI redesign MUST be proposed as a complete OpenSpec Change package under `openspec/changes/<change-id>/` in `risense-ai/respire` and receive Maintainer approval (`spec:approved`) before any implementation branch is opened.

#### Scenario: Implementation attempted without an approved Change
- **GIVEN** a proposed feature has no approved Change package in `openspec/changes/`
- **WHEN** an Implementer Agent runs `node process/scripts/respire-process.mjs next` or prepares to branch
- **THEN** the workflow MUST block execution (exit code `2`) and instruct the Agent to request Maintainer approval first

### Requirement: English-Only Repository Policy (Zero Non-i18n CJK)
All documentation, OpenSpec specs, source code, inline comments, scripts, CI workflows, commit messages, PR bodies, and GitHub Issues in `risense-ai/respire` MUST be written in English. Localized UI strings SHALL exist only inside dedicated UI i18n paths and i18n test fixtures.

#### Scenario: Non-i18n CJK text committed to docs or code
- **GIVEN** a PR adds Chinese characters inside a specification, Go/Rust source file, comment, or workflow outside exempted i18n paths
- **WHEN** CI runs `validate-openspec.mjs` or `check-guardrails.mjs`
- **THEN** the check MUST fail with a non-zero exit code and report the exact `file:line` location

### Requirement: Change Artifact Completeness & Line Limits
Each non-archive Change directory MUST contain `proposal.md`, `design.md`, `tasks.md`, and at least one `specs/<domain>/spec.md` containing `MUST`/`SHALL` requirements and `#### Scenario:` (`GIVEN`/`WHEN`/`THEN`) blocks; non-archive `.md` files under `openspec/` MUST NOT exceed 400 lines.

#### Scenario: Oversized or incomplete Change submitted
- **GIVEN** a PR adds an OpenSpec file exceeding 400 lines or omits `tasks.md`
- **WHEN** CI runs `node process/scripts/validate-openspec.mjs`
- **THEN** validation MUST fail and name every violating file

### Requirement: Traceable Issue & Milestone Metadata
Every scheduled orchestration Issue MUST carry a valid `<!-- respire-card ... -->` metadata block linking `id`, `change`, `milestone`, `target_repo`, and `depends_on`; every implementation PR MUST attach the matching Milestone and include `Fixes <owner/repo>#<issue>`.

#### Scenario: Issue missing mandatory OpenSpec metadata
- **GIVEN** a newly opened feature Issue omits its Change ID or E2E verification reference
- **WHEN** Triager inspects the Issue
- **THEN** Triager MUST apply `metadata:invalid` or `needs-info` and withhold scheduling until completed

### Requirement: Expanded Monorepo No-Drift Coverage
`scripts/check-sync-alignment.mjs` SHALL cover `core-engine`, `runtime-storage`, and `client2-host` changes in addition to `runtime-http`, `model-catalog`, `client2-ui`, and `cli-surface`.

#### Scenario: Storage, core engine, and host changes require governance sync or valid waiver
- **GIVEN** a PR modifying files under `apps/core/crates/`, `apps/runtime/crates/storage/src/`, or non-catalog `apps/client2/internal/host/`
- **WHEN** `scripts/check-sync-alignment.mjs` evaluates changed files and the PR body
- **THEN** the check fails closed unless corresponding governance/fixture specs or a valid standalone `No-Drift: internal-bugfix (<reason>)` waiver with a non-deleted regression test are present.

### Requirement: Workflow Action SHA Pinning, Source Anchors, and Verifier Severity Triage
All remote GitHub Actions references MUST pin 40-hex commit SHAs (`scripts/check-guardrails.mjs`), active OpenSpec governance docs SHALL maintain valid source path and OpenAPI route anchors without line-number links (`process/scripts/validate-openspec.mjs`), and `process/roles/verifier.md` MUST classify blocking P0/P1 defects separately from non-blocking P2 advisories.

#### Scenario: Unpinned workflow actions or stale governance anchors fail local gates
- **GIVEN** a workflow with a tag-only `uses:` ref or an active OpenSpec doc referencing a deleted repo path or unknown `/v1/` route
- **WHEN** `scripts/check-guardrails.mjs` and `process/scripts/validate-openspec.mjs` execute
- **THEN** both validators exit non-zero and identify the exact offending path or reference.

### Requirement: Two-Phase Post-Merge Evidence Registration
Automated `evidence-register` in `.github/workflows/verify.yml` SHALL require a completed green `CI` (`ci-gate`) run on `main` (`--require-main-ci`) before closing cards or unlocking downstream DAG tasks.

#### Scenario: Failed or incomplete main CI prevents premature card closure
- **GIVEN** a merged commit on `main` whose `ci-gate` check run is missing, pending, cancelled, or failed
- **WHEN** `evidence-register --require-main-ci` runs
- **THEN** no Evidence marker is posted and the linked card remains open.

### Requirement: [REQ-GOV-001] Mode A Resource-First Commit Ordering
Every non-waived branch modifying governed product code under `apps/` MUST commit each target surface's governing Resource updates (matching `openspec/` domain specs or declared `Surfaces:` change docs, `contracts/`, or `prototypes/`) in a strictly earlier commit than the first commit modifying that surface's `apps/` product code. Mixing a surface's initial Resource updates and `apps/` edits in the same commit MUST fail closed.

#### Scenario: Product edits before or mixed with initial Resource commit are rejected
- **GIVEN** a feature branch from `main` without a prior Resource commit
- **WHEN** `scripts/check-spec-gate.mjs --staged` or `scripts/check-sync-alignment.mjs` evaluates a commit touching `apps/` product code
- **THEN** the check fails closed until Resource updates are committed first.

### Requirement: [REQ-GOV-002] Pre-Write Tool Gate and Repository Git Hooks
`scripts/check-spec-gate.mjs`, `.githooks/pre-commit`, `.githooks/pre-push`, and `process/scripts/respire-process.mjs` (`hooks-install`, `spec-check`, `spec-unlock`, `spec-status`) MUST enforce Resource-first verification before governed `apps/` product code is edited or committed, accepting either a clean prior Resource commit covering the target surface or a valid worktree-local bugfix unlock receipt citing an existing spec anchor. In `--hook-stdin` mode (scoped to structured file-edit and enumerated MCP file tools), built-in non-MCP read-only tools and verified non-product file writes SHALL return `allow`. `Task`/subagent runners, unenumerated MCP tools, unverifiable or >16-deep write calls, out-of-repo relative `cwd`s, real `apps/` directory or repo-root targets, and arbitrary shell-execution tools MUST fail closed with `deny` (shell-driven edits are enforced deterministically at `pre-commit`, `pre-push`, and CI).

- Path classification MUST resolve symlinks and `..` components in filesystem order, without discarding parent components before filesystem resolution, so aliases into governed `apps/` paths cannot bypass the gate.
- The hook MUST decode Git C-quoted paths before classification. Invalid escapes or UTF-8, incomplete or inconsistent counted unified hunks, and any other unclassifiable patch section MUST fail closed even alongside valid targets. The hook MUST enforce separate limits of 512 unique targets and 16,384 raw path items; duplicate targets SHALL count once toward the target limit but every raw item SHALL consume the work budget.
- The gate MUST reject additions and modifications to unregistered `apps/<name>/` and top-level `apps/*.<ext>` product files before considering merge allowances, unlock receipts, or committed Resource checks. These changes require explicit surface registration. The `--hook-stdin` pre-write hook MUST also fail closed on deletion targets in those unregistered surfaces. The Git-based checks (`--staged`, `--ci-range`, and `check-sync-alignment.mjs`) SHALL permit cleanup that only deletes existing Git-tracked unregistered `apps/` product files, without triggering unregistered-surface denials or deletion blocks under an internal-bugfix waiver or unlock receipt.

#### Scenario: Pre-write hook blocks unverified product code edits
- **GIVEN** a worktree lacking a prior Resource commit and lacking a valid bugfix unlock receipt
- **WHEN** a pre-write hook invokes `node scripts/check-spec-gate.mjs --hook-stdin` targeting governed `apps/` product code
- **THEN** the gate returns `{"decision":"deny",...}` with remediation commands.

### Requirement: [REQ-GOV-003] Full-Surface No-Drift Coverage and Bounded Bugfix Waivers
The pre-write hook, `scripts/check-spec-gate.mjs --staged`, `--ci-range`, and `scripts/check-sync-alignment.mjs` SHALL cover all non-test product code across registered `apps/{core,runtime,cli,client2}/` roots and MUST fail closed for unregistered `apps/<name>/` or top-level `apps/*.<ext>` product files, including case variants, when those files are added or modified. Only the Git-based checks SHALL exempt cleanup that only deletes existing Git-tracked unregistered `apps/` product files. The `--hook-stdin` pre-write hook MUST fail closed on unregistered product targets, including deletions. Registration in `SURFACE_RULES` (`scripts/sync-surfaces.mjs`) and governing specs MUST precede product edits; editing governance specs alone SHALL NOT register a surface. Non-product paths, including apps/README.md, `apps/<name>/{docs,scripts,vendor,third-party,examples,fixtures,build,npm,connectors,test-cases,test-support,contracts,.cargo}/`, unit tests, and existing locale exemptions, SHALL remain exempt.

`scripts/check-sync-alignment.mjs` SHALL reject test-only substitutes for spec/contract/prototype updates, SHALL require `client2-ui` changes to sync both `prototypes/` and `openspec/` (or `prototypes/UI_PREVIEW_SPEC.md`), and SHALL restrict `No-Drift: internal-bugfix (<reason>)` waivers to at most 5 modified (non-added, non-deleted) registered product files citing an existing `REQ-*`, `L-*`, or `openspec/specs/` anchor. Internal-bugfix waivers and unlock receipts SHALL NOT authorize additions or modifications to unregistered app products. Cleanup that only deletes existing Git-tracked unregistered product files SHALL NOT trigger waiver or receipt deletion blocks in the Git-based checks.

#### Scenario: Broad or unreferenced bugfix waiver fails closed
- **GIVEN** a PR declaring `No-Drift: internal-bugfix` without a spec anchor, deleting a registered product file, or editing more than 5 product files
- **WHEN** `scripts/check-sync-alignment.mjs` runs
- **THEN** the check fails closed and reports the exact waiver violation.

#### Scenario: Unregistered app products are blocked across the full enforcement chain
- **GIVEN** a target such as apps/neo/crates/engine/src/lib.rs, apps/NEW/x.rs, or apps/evil.rs has no registered surface
- **WHEN** the pre-write hook, `--staged`, `--ci-range`, or `check-sync-alignment.mjs` evaluates a change to that target
- **THEN** each gate MUST reject an addition or modification even with prior committed Resource updates, a bugfix unlock receipt, or an internal-bugfix waiver. If the existing Git-tracked target is only deleted for cleanup, `--staged`, `--ci-range`, and `check-sync-alignment.mjs` SHALL allow the deletion without triggering an unregistered-surface denial or a waiver or receipt deletion block. The `--hook-stdin` pre-write hook MUST deny the deletion target. Non-product docs, scripts, and unit tests remain exempt.

### Requirement: [REQ-GOV-004] Feature Inventory Parity Ratchet
`openspec/feature-inventory.json` and `scripts/check-feature-inventory.mjs` MUST maintain bidirectional parity with canonical `REQ-*` requirements, all 16 Client2 views, core black-box scenarios, CLI baseline inventory, and the OpenAPI v1 route floor, failing CI if any inventoried capability is removed without an explicit `## REMOVED Requirements` OpenSpec delta.

#### Scenario: Removing an inventoried capability without an OpenSpec removal delta fails CI
- **GIVEN** a branch drops an inventoried `REQ-*` requirement, Client2 view, scenario, or OpenAPI route
- **WHEN** `scripts/check-feature-inventory.mjs --base <base-sha>` runs
- **THEN** the ratchet fails closed and identifies each missing item.
