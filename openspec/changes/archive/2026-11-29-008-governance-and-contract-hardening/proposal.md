# Change 008: Monorepo Governance, Contract Parity, and Guardrail Hardening

## Why

Post-cutover verification of `risense-ai/respire` identified concrete parity and governance gaps:
1. Live Runtime HTTP v1 lacked `POST /v1/models/probe` and `POST /v1/models/delete`, leaving `apps/runtime/scripts/v1-reviewed-route-gaps.json` non-empty and creating contract-to-runtime divergence.
2. `scripts/check-sync-alignment.mjs` covered only four surfaces and omitted `core-engine`, `runtime-storage`, and non-catalog `apps/client2/internal/host/` files.
3. Workflow action references across `.github/workflows/ci.yml`, `.github/workflows/verify.yml`, and `.github/workflows/release.yml` were not uniformly pinned to immutable 40-hex commit SHAs.
4. `process/roles/verifier.md` lacked explicit P0/P1 blocking vs P2 advisory triage and scope/sibling-path discipline, while `process/scripts/validate-openspec.mjs` only checked relative Markdown links rather than verifying source path anchors and OpenAPI routes.
5. `evidence-register` ran immediately on `main` pushes instead of waiting for `main` CI confirmation, and `apps/client2/` lacked automated bundle byte budgets and 16-page prototype-to-frontend parity tests.

## Goals

- Close all OpenAPI route parity gaps by implementing `POST /v1/models/probe` and `POST /v1/models/delete` in Runtime HTTP v1 and setting `apps/runtime/scripts/v1-reviewed-route-gaps.json` to `[]`.
- Expand No-Drift governance rules, add deterministic Verifier P0/P1 vs P2 triage rules, enforce immutable 40-hex workflow action SHA pins, verify source/route anchors in `validate-openspec.mjs`, gate `evidence-register` on green `main` CI, and enforce Client2 frontend budgets and prototype parity.
