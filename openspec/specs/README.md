# openspec/specs — Canonical System Specifications

This directory stores **verified and canonical** Respire system specifications organized by domain.

- [Governance, OpenSpec Workflow & Language Policy](governance/spec.md) is canonical after Changes 001, 008, and 009 (`REQ-GOV-001`–`REQ-GOV-004`).
- [Runtime OpenAPI 3.1 & Transition Contract](runtime-api/spec.md) is canonical after Changes 002, 007, and 008.
- [Architecture Guardrails & Code Slimming](architecture-guardrails/spec.md) is canonical after Change 004.
- [Prototypes, E2E Suite & Visual UI Preview](prototypes-and-e2e/spec.md) is canonical after Changes 005, 007, and 008.
- [Multi-Agent Automation & Lessons Loop](agent-workflow/spec.md) is canonical after Change 006.
- [Model Lifecycle, Catalog, Probe & Shadow Switch](model-lifecycle/spec.md) tracks curated model catalog, probe admission, scratch isolation, and background wait invariants (`REQ-MODEL-001`–`REQ-MODEL-005`).
- [Desktop Client2 UI & Host Shell](desktop-ui/spec.md) tracks 16-view parity, layout stability, Models target display, and thin host boundaries (`REQ-UI-001`–`REQ-UI-005`).
- [CLI, TUI, MCP Stdio & Runtime Supervision](cli-and-mcp/spec.md) tracks CLI thin isolation, legacy command inventory, capability negotiation, and Windows transport (`REQ-CLI-001`–`REQ-CLI-004`).
- [Storage Authority, Migrations & Vault Compatibility](storage-and-vault/spec.md) tracks SQLite authority, expand-only migrations, Vault v1–v4 crypto continuity, and fail-closed verification (`REQ-STORE-001`–`REQ-STORE-004`).
- Machine-readable capability parity is tracked in [`openspec/feature-inventory.json`](../feature-inventory.json) and enforced by `scripts/check-feature-inventory.mjs`.
- Active Changes and archived Changes are tracked in the [roadmap](../ROADMAP.md).
- Once a Change passes independent Verifier sign-off and merges, Scribe merges its `specs/<domain>/spec.md` deltas into this directory.
