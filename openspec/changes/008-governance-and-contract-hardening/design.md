# Design: Change 008 Governance, Contract Parity, and Guardrail Hardening

## 1. Zero Runtime OpenAPI Route Gaps
- Bind `POST /v1/models/probe` (`probeModel`) and `POST /v1/models/delete` (`deleteModelWeight`) in `apps/runtime/crates/commands/src/runtime_http/v1/model_actions.rs` and merge into `apps/runtime/crates/commands/src/runtime_http/v1.rs`.
- `probeModel` validates ONNX engines (`cpu`, `gpu`, `npu`), resolves catalog/override assets with fail-closed local registry reads and no symlinks, returns HTTP 404 RFC 9457 Problem JSON if candidate weights are missing, runs `core_sdk::model_probe::run` off locks in `spawn_blocking`, and emits `ModelProbeResponse`.
- `deleteModelWeight` validates model/variant with fail-closed local registry reads, reserves `ModelSwitchReservation`, inspects `LocalStore` active and pending selections (including implicit `m3`), returns HTTP 409 `active_model` or `operation_in_progress`, HTTP 404 when weight files are absent, removes non-active weight/companion files while preserving shared tokenizers, and emits `DeleteModelWeightResponse`.
- Register both endpoints in `apps/runtime/crates/commands/src/runtime_http/v1/route_parity.rs` and empty `apps/runtime/scripts/v1-reviewed-route-gaps.json` to `[]`.

## 2. Verifier Triage, Expanded No-Drift, and Workflow Pinning
- Expand `scripts/check-sync-alignment.mjs` with `core-engine`, `runtime-storage`, and `client2-host` rules alongside tests in `scripts/check-sync-alignment.test.mjs`.
- Document P0/P1 blocking defects vs P2 non-blocking advisories plus strict scope and sibling-caller audit rules in `AGENTS.md`, `process/roles/verifier.md`, and `.github/PULL_REQUEST_TEMPLATE.md`.
- Enforce 40-hex commit SHA pinning for all remote `uses:` actions in `.github/workflows/` via `scripts/check-guardrails.mjs`, and pin all remote action refs in `.github/workflows/ci.yml`, `.github/workflows/verify.yml`, and `.github/workflows/release.yml`.

## 3. Anchor Verification, Two-Phase Evidence, and Client2 Prototype Parity
- Extend `process/scripts/validate-openspec.mjs` to reject line-number anchors in active OpenSpec docs and verify concrete repo path anchors and explicit OpenAPI routes cited in `openspec/specs/runtime-api/spec.md`.
- Update `process/scripts/lib/lifecycle.mjs` (`--require-main-ci`) and `.github/workflows/verify.yml` (`workflow_run` on `CI` completed) so automatic post-merge `evidence-register` executes only after `main` CI concludes green.
- Add `apps/client2/scripts/test-prototype-and-budget.mjs` wired into `apps/client2/scripts/run-frontend-ci.mjs` to enforce frontend `.js`/`.css`/`.html`/per-file byte budgets, 16-page `prototypes/pages/` to Client2 frontend module parity, shared fluid scaling token parity, and zero OpenAPI route gaps.
