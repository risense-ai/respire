# Day-2 Feature, Bugfix & Change Lifecycle

Use this playbook from the `risense-ai/respire` repository root. The [execution guide](AGENT_EXECUTION_GUIDE.md) covers dispatch and worktree setup.

---

## 1. Standard Eight-Step Autonomous Loop

```text
1. Maintainer Intent or Bug Report (user outcome or broken spec behavior)
2. Triager Agent drafts OpenSpec Change (`proposal.md`, `design.md`, `tasks.md`, `specs/<domain>/spec.md`)
   OR opens a bug card referencing the violated spec
3. [HUMAN FRONT GATE] Maintainer reviews spec + HTML prototype -> adds `spec:approved`
4. Implementer / Bugfixer runs `next` and `claim` -> works in `../.worktrees/<card-id>/respire`
5. Validate OpenSpec, run monorepo guardrails, and verify affected tests and UI previews
6. Implementer runs `mark-verify <CARD>` -> Fresh Read-Only Verifier Agent runs `review-next`, audits & runs `post-verdict` (turning `verdict-gate` green)
7. [HUMAN BACK GATE] Maintainer inspects UI Preview + verdict -> Approves PR (GitHub Auto-Merge completes merge; Bot `evidence-register` closes Issue & unlocks downstream DAG)
8. Scribe Agent runs `archive-next`, merges delta specs into `openspec/specs/`, archives Change, and logs `LESSONS.md`;
   Release Manager runs `release-check` and pushes independent component tag (`runtime-v*`, `cli-v*`, or `client2-v*`) when releasing
```

For Change `008` and later, obtain `spec:approved` on the `openspec/` design and specs first. Land new endpoints in [OpenAPI](../contracts/runtime-api/openapi.yaml), regenerated [Runtime SDKs](../packages/README.md), and their Runtime and Client2 implementation in one PR. The [reviewed route gap list](../apps/runtime/scripts/v1-reviewed-route-gaps.json) must remain `[]`.

---

## 2. Change, Bugfix & Review Recipes

Recipes A through D follow the **Mode A Resource-First Gate & Monorepo No-Drift Rule**. Commit affected Resource updates (`openspec/`, `contracts/`, `prototypes/`) BEFORE modifying or committing governed product code under `apps/`, and keep `openspec/feature-inventory.json` synchronized with zero silent capability removals.

### Recipe A: Adjusting a Client2 UI Screen or Interaction

- **Example**: Redesigning the Models card layout or adding a filter bar on `workspace.html`.
- **Execution Chain**:
  1. **Spec + Prototype First**: Draft `openspec/changes/NNN-<slug>/` and update `prototypes/pages/<page>.html` and `prototypes/mock-api/` deterministic fixtures (using fluid `rem` tokens and isolated `i18n` keys for `en` + `zh`).
  2. **Front-Gate Approval**: Maintainer opens `prototypes/pages/<page>.html` directly in a browser, confirms look/states, and sets `spec:approved`.
  3. **Isolated Implementation (`risense-ai/respire`)**. Keep product changes in `apps/client2/` and use the existing `packages/runtime-sdk-go` and SSE streams. Keep `go-sqlite3` and Go state machines out of Client2. Include the approved specs, prototypes, and `test-cases/client2-e2e/` updates in the implementation PR.
  4. **Path-Filtered CI & Visual Verification**. `ci.yml` runs the applicable Client2 and guardrail checks. For eligible PRs, `e2e.yml` publishes fresh `en` and `zh` Playwright screenshots and recordings for review.
  5. **Visual Sign-Off & Independent Release**: Maintainer reviews PR screenshots/MP4 + Verifier `PASS` -> merges -> Release Manager ships `client2-vX.Y.Z` independently of CLI/Runtime.

### Recipe B: Adjusting a CLI Subcommand or TUI Screen

- **Example**: Adding a structured filter flag to `rsrs recall` or a new view inside `rsrs tui`.
- **Execution Chain**:
  1. **Contract Check First**: Check if `contracts/runtime-api/openapi.yaml` supports the capability. If an additive API change is needed, include it, the regenerated SDKs, and the implementation in the same PR. Run `oasdiff breaking`.
  2. **Thin Client Implementation (`risense-ai/respire`)**: Implementer modifies `apps/cli/` (`<= 600` lines/file), negotiates capability flags via `GET /v1/health` (fallback cleanly if connected to an older Runtime), and adds black-box tests in `test-cases/cli-e2e/`.
     Include the updated CLI spec and black-box tests in the implementation PR.
  3. **Prohibited Shortcuts**: NEVER pull server/storage crates into `apps/cli/Cargo.toml`, NEVER compare version strings, and NEVER add stop-Runtime/`Paused` logic.
  4. **CI & Release**. `ci.yml` runs CLI and guardrail checks plus contract, OpenSpec, and component checks triggered by the changed paths. The Release Manager ships `cli-vX.Y.Z` (including the NPM `@rsrsai/*` packages and the legacy `respire-cli` mirror).

### Recipe C: Supporting a New Embedding Model or Hardware Engine in Runtime

- **Example**: Adding support for a new multilingual model family or a verified hardware accelerator.
- **Execution Chain**:
  1. **Spec & Catalog Design**: Define model ID, minimal asset manifest (no redundant `.onnx` on CPU-only ORT), SHA-256 checksums, immutable source URLs + mirror templates, and engine availability flags (`available: bool`, `reason`) in the Change delta spec.
  2. **Pure Core vs. Runtime Split (`risense-ai/respire`)**:
     - If tokenization/pooling/tensor math requires kernel support, update `apps/core/` first (strictly in-memory buffers only; `core-ci` + `runtime-ci` run together automatically).
     - Register the model entry inside `apps/runtime/` single authoritative catalog (`GET /v1/models/catalog`), obeying **1x streaming SHA-256**, foreground preemption, non-blocking `model.switch`, and clean `pending` rollback.
  3. **Zero Client Hardcoding**: `apps/cli` and `apps/client2` MUST discover the new model dynamically via `/v1/models/catalog` and `/v1/models/active-assets` with zero hardcoded model lists or client-side downloaders.
  4. **Verification & Release**: Verifier runs `test-cases/scenarios/` model switch, cancel, and concurrent `recall` tests; Release Manager ships `runtime-vX.Y.Z`.
     Land the catalog entry, delta spec, and scenario updates in the same PR, together with OpenAPI and regenerated SDKs if the API changes.

### Recipe D: Fixing a Bug (Regression-First Bugfix Workflow)

- **Case 1 — Lightweight Bugfix (Existing Spec Already Defines Correct Behavior)**:
  1. **Bug Card (`respire-card`)**: Open or claim an Issue citing the exact violated `openspec/specs/<domain>/spec.md` § section and reproduction steps (no new 4-file OpenSpec Change needed when contracts and UX do not change). Wait for Maintainer `spec:approved`.
  2. **Fail-First Regression Test**: Inside `../.worktrees/<card-id>/respire`, write a failing unit test or `test-cases/` reproduction scenario FIRST, confirm it fails before patching, then apply the minimal English-only fix (`<= 600` lines/file, preserving all 4-layer boundaries).
  3. **Bounded No-Drift Waiver & Hand-Off**. Run `node process/scripts/respire-process.mjs spec-unlock --bugfix --ref <REQ-ID|L-NNN|openspec/specs/...> --reason "<why>"` before editing `apps/`, and include `No-Drift: internal-bugfix (<ref>: <reason>)` in the PR description only when specs, contracts, and UI stay unchanged (max 5 modified product files, zero added/deleted product files). Include the fail-first regression test in that PR and record its failure before the fix and its pass after. Run `check-guardrails.mjs`, `check-feature-inventory.mjs`, and the affected component tests, link the Milestone and `Fixes <repo>#<num>`, and run `respire-process.mjs mark-verify <CARD>`.
  4. **`LESSONS.md` 3-Strike Audit**. Record non-trivial or recurring root causes in `LESSONS.md` in the same PR. If the failure pattern reaches three occurrences, file a `guardrail` Issue to add an automated static or CI parity check.
- **Case 2 — Spec-Changing Bugfix (Contract, Behavior, or UI Flow Changes)**:
  - Follow the eight-step loop for a standard Change. Land the fix with its delta spec, applicable contract and SDK or prototype updates, and regression coverage in the same PR. Run `oasdiff` for OpenAPI changes.

### Recipe E: Self-Dispatching Task & Review Discovery

Any agent session can self-dispatch cleanly with zero external orchestration:
1. **Implementer / Bugfixer Loop**: `respire-process.mjs sync` -> `next` (exit `2` = stop) -> `claim <CARD>` -> `.worktrees/` fix/feature + tests -> PR -> `mark-verify <CARD>`.
2. **Independent Reviewer / Verifier Loop**: `respire-process.mjs review-next` (exit `2` = stop) -> read-only diff, CI, OpenSpec, UI Preview, & `test-cases/` audit -> `post-verdict <owner/repo#pr> --head-sha <head-sha> --verdict <PASS|CONDITIONAL|REJECT> --summary "..."`.
3. **Maintainer Merge Loop**: Approve the PR after CI and verdict gates pass. Evidence registration records the merge, closes the active card, and unlocks downstream cards. Use `complete <CARD> --pr <PR_URL>` when manual completion is needed.
4. **Scribe & Release Loop**: `respire-process.mjs archive-next` -> archive finished Change; `respire-process.mjs release-check <component> <X.Y.Z>` -> tag & ship independently.
