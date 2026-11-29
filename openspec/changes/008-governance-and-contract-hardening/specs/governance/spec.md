# Delta Specification: Governance & Evidence Integrity (Change 008)

## ADDED Requirements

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
