# Tasks: Change 008 Governance, Contract Parity, and Guardrail Hardening

- [ ] 1. Author `openspec/changes/008-governance-and-contract-hardening/` and update `AGENTS.md`, `process/roles/verifier.md`, and `.github/PULL_REQUEST_TEMPLATE.md`.
- [ ] 2. Implement `POST /v1/models/probe` and `POST /v1/models/delete` in `apps/runtime/crates/commands/src/runtime_http/v1/model_actions.rs`, update `apps/runtime/crates/commands/src/runtime_http/v1/route_parity.rs`, and empty `apps/runtime/scripts/v1-reviewed-route-gaps.json`.
- [ ] 3. Add `core-engine`, `runtime-storage`, and `client2-host` rules to `scripts/check-sync-alignment.mjs` and tests in `scripts/check-sync-alignment.test.mjs`.
- [ ] 4. Add workflow action SHA-pin enforcement to `scripts/check-guardrails.mjs` and pin all workflow actions in `.github/workflows/ci.yml`, `.github/workflows/verify.yml`, and `.github/workflows/release.yml`.
- [ ] 5. Extend `process/scripts/validate-openspec.mjs` with source path and OpenAPI route verification, and implement two-phase `evidence-register --require-main-ci` in `process/scripts/lib/lifecycle.mjs` and `.github/workflows/verify.yml`.
- [ ] 6. Add `apps/client2/scripts/test-prototype-and-budget.mjs` into `apps/client2/scripts/run-frontend-ci.mjs`.
- [ ] 7. Verify all Rust, Go/Frontend/Playwright E2E, OpenSpec, guardrail, route-parity, and CI gates, and enable `required_conversation_resolution` on `main`.
