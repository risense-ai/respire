# Respire Transformation Master Roadmap (OpenSpec 001–013)

Read the [execution guide](AGENT_EXECUTION_GUIDE.md) and [feature lifecycle](FEATURE_LIFECYCLE.md), then run `node process/scripts/respire-process.mjs next` from the monorepo root.

---

## 1. Stage Dependency DAG (`001` -> `013`)

```mermaid
flowchart LR
    C01["001 (M1)<br/>SSOT / English-Only / Milestones / Branch Protection"] --> C02["002 (M2)<br/>OpenAPI 3.1 + SSE + SDK Codegen"]
    C02 --> C03["003 (M3)<br/>Open-Source Monorepo (Core+Runtime+CLI+Client2)<br/>Path-Filtered CI + Release Fan-Out"]
    C03 --> C04["004 (M4)<br/>CI Guardrails + 60%+ Code Slimming"]
    C02 --> C05["005 (M5)<br/>16 HTML Prototypes + Black-Box E2E<br/>+ Client2 PR UI Preview"]
    C04 --> C06["006 (M6)<br/>6-Role Maker-Checker Loop<br/>+ Nightly LESSONS Guardrail Audits"]
    C05 --> C06
    C06 --> C07["M7: 007 Client2 Models & Layout Stability"]
    C07 --> C08["008 Governance & Contract Hardening"]
    C08 --> C09["009 Mode A Spec-First Gate & Feature Inventory Parity"]
    C07 --> C10["010 Client2 Warm Paper & Amber Polish"]
    C09 --> C10B["010 Headless Linux Credentials (env / RSRS_SUPER_FILE / keyutils)"]
    C09 --> C11A["011 Diary SSE Progress & Resume"]
    C09 --> C11B["011 Windows Windowless Runtime & Autostart"]
    C09 --> C12["012 Runtime Opt-In LAN Access & Token Auth"]
    C12 --> C13["013 Runtime LAN Security Hardening"]
```

- **Repository**: `risense-ai/respire` owns the product, OpenSpec, contracts, prototypes, acceptance tests, and process tooling. The `risense-ai/respire-resources` archive preserves M1–M6 governance history and the [original Change 007 proposal](https://github.com/risense-ai/respire-resources/pull/56). Active cards live in `risense-ai/respire` and use [Project #1](https://github.com/orgs/risense-ai/projects/1). Legacy `risense-ai/respire-core` remains private.

---

## 2. OpenSpec Change Summary

| Change | Milestone | Core Objective | Status |
| --- | --- | --- | --- |
| [001-resources-openspec-foundation](changes/archive/2026-11-23-001-resources-openspec-foundation/proposal.md) | `M1` | SSOT repo, Zero-CJK English-only gate, Milestones/Labels, branch protection, Project #1 sync | `archived`; see the [canonical governance spec](specs/governance/spec.md) |
| [002-runtime-openapi-v1-migration](changes/archive/2026-11-27-002-runtime-openapi-v1-migration/proposal.md) | `M2` | Full V1 `openapi.yaml` (REST+SSE), Rust/Go/TS SDKs, legacy JSON-RPC shim, Windows plugin migration | `archived`; see the [canonical Runtime API spec](specs/runtime-api/spec.md) |
| [003-monorepo-merge-and-release-bridge](changes/003-monorepo-merge-and-release-bridge/proposal.md) | `M3` | Import open-source `core`, `runtime`, filtered `cli`, `client2` into `risense-ai/respire`; path CI + Release Fan-Out | `in_progress` (`CARD-006`–`CARD-009` done; `CARD-005` `needs:human` remains) |
| [004-ci-guardrails-and-code-slimming](changes/archive/2026-11-27-004-ci-guardrails-and-code-slimming/proposal.md) | `M4` | Hard CI guardrails (deps, Zero-CJK, 600-line ratchet, route parity) + 4-app slimming | `archived`; see the [canonical architecture guardrails spec](specs/architecture-guardrails/spec.md) |
| [005-prototypes-and-e2e-acceptance](changes/archive/2026-11-27-005-prototypes-and-e2e-acceptance/proposal.md) | `M5` | 16 HTML prototypes, Mock API, Windows & cross-app E2E suite, Playwright PR UI Preview | `archived`; see the [canonical prototypes and E2E spec](specs/prototypes-and-e2e/spec.md) |
| [006-multi-agent-automation-workflow](changes/archive/2026-11-28-006-multi-agent-automation-workflow/proposal.md) | `M6` | Six-role separation, `respire-process` CLI, Bot Evidence registration, nightly `LESSONS.md` audits | `archived`; see the [canonical agent workflow spec](specs/agent-workflow/spec.md) |
| [007-client2-models-and-layout-stability](changes/archive/2026-11-29-007-client2-models-and-layout-stability/proposal.md) | `M7` | Client2 desktop stability, curated model catalog and variant lifecycle, Models and Overview cards | `archived`; see the [canonical Runtime API](specs/runtime-api/spec.md) and [prototypes specs](specs/prototypes-and-e2e/spec.md) |
| [008-governance-and-contract-hardening](changes/archive/2026-11-29-008-governance-and-contract-hardening/proposal.md) | `—` | HTTP v1 `46/46` route parity, SHA-pinned workflows, two-phase Evidence gate, frontend budgets & No-Drift expansion | `archived`; see [governance](specs/governance/spec.md), [Runtime API](specs/runtime-api/spec.md), and [prototypes specs](specs/prototypes-and-e2e/spec.md) |
| [009-spec-first-resource-gate](changes/archive/2026-12-03-009-spec-first-resource-gate/proposal.md) | `—` | Mode A Resource-First commit ordering, pre-write & Git hook gates, full-surface No-Drift, bounded bugfix waivers & feature inventory ratchet | `archived`; see [governance](specs/governance/spec.md) and [feature-inventory.json](feature-inventory.json) |
| [010-client2-warm-paper](changes/archive/2026-12-01-010-client2-warm-paper/proposal.md) | `M7` | Warm Paper & Amber polish, close confirmation (`closeBehavior`), 1s live telemetry, and overlay quickpanel tips | `archived`; see the [canonical desktop UI spec](specs/desktop-ui/spec.md) (`#175`) |
| [010-headless-linux-credentials](changes/archive/2026-12-01-010-headless-linux-credentials/proposal.md) | `—` | Linux-only `--no-keyring`/`env` transaction custody, `keyutils` fallback, `RSRS_SUPER_FILE`, and provider env fallback | `archived`; see [CLI/MCP](specs/cli-and-mcp/spec.md) and [storage/vault specs](specs/storage-and-vault/spec.md) (`#173`) |
| [011-diary-sse-progress-and-resume](changes/archive/2026-12-03-011-diary-sse-progress-and-resume/proposal.md) | `—` | Structured `OperationStatus` phase/count progress, 100 ms diary SSE throttling, and idempotent candidate resume | `archived`; see [Runtime API](specs/runtime-api/spec.md) and [desktop UI specs](specs/desktop-ui/spec.md) (`#168`, `#181`) |
| [011-windows-windowless-runtime-and-autostart](changes/archive/2026-12-03-011-windows-windowless-runtime-and-autostart/proposal.md) | `—` | Windows `CREATE_NO_WINDOW` runtime self-detach, native `GetExtendedTcpTable` lookup (no `netstat.exe`), and one-shot autostart | `archived`; see [CLI/MCP](specs/cli-and-mcp/spec.md) and [architecture guardrails](specs/architecture-guardrails/spec.md) (`#179`, `#180`) |
| [012-runtime-lan-token-auth](changes/archive/2026-12-03-012-runtime-lan-token-auth/proposal.md) | `—` | Opt-in `--allow-lan` (`0.0.0.0`) IPv4 bind policy, salted-hash LAN token lifecycle, and Model 1 route/Origin pinning | `archived`; see [architecture guardrails](specs/architecture-guardrails/spec.md) (`#184`, `#188`) |
| [013-runtime-lan-security-hardening](changes/archive/2026-12-03-013-runtime-lan-security-hardening/proposal.md) | `—` | Restrict `cli.exec`/`model.configure`/host login/`proxy_url` to loopback, allow loopback `RSRS_RPC_TOKEN` coexistence, and symlink-harden `persist_token` | `archived`; see [architecture guardrails](specs/architecture-guardrails/spec.md) (`#189`, `#190`) |

---

## 3. Historical and Active GitHub Issue DAG

The table preserves original issue references and target repositories for earlier milestones.

| Card | Milestone | Issue Ref | Target Repo | Depends On | Summary |
| --- | --- | --- | --- | --- | --- |
| `CARD-001` | `M1` | [respire-resources#1](https://github.com/risense-ai/respire-resources/issues/1) | `respire-resources` | — | Authorize & sync org GitHub Project #1 (`DONE`) |
| `CARD-002` | `M1` | [respire-resources#2](https://github.com/risense-ai/respire-resources/issues/2) | `respire-core` | — | Pre-open-source audit of `respire-core` & sync templates (`DONE`) |
| `CARD-003` | `M2` | [respire-resources#3](https://github.com/risense-ai/respire-resources/issues/3) | `respire-resources` | — | Finalize OpenAPI 3.1 auth/error details, golden JSON fixtures & `oasdiff` gate |
| `CARD-004` | `M2` | [respire#1](https://github.com/risense-ai/respire/issues/1) | `respire` | `respire-resources#3` | Build `sync-contracts` & Rust/Go/TS SDK codegen pipeline |
| `CARD-005` | `M3` | [respire#2](https://github.com/risense-ai/respire/issues/2) | `respire` | — | Freeze legacy code repos (`runtime`/`cli`/`client2`) & publish migration notice (`needs:human`, deferred post-`-dev.1`) |
| `CARD-006` | `M3` | [respire#3](https://github.com/risense-ai/respire/issues/3) | `respire` | — | Import `respire-runtime` history into `apps/runtime` & wire `runtime-ci` |
| `CARD-007` | `M3` | [respire#4](https://github.com/risense-ai/respire/issues/4) | `respire` | — | Strip 54k legacy server lines & import `respire-cli` into `apps/cli` |
| `CARD-008` | `M3` | [respire#5](https://github.com/risense-ai/respire/issues/5) | `respire` | — | Import `respire-client2` into `apps/client2` & verify path-filtered `ci-gate` |
| `CARD-009` | `M3` | [respire#6](https://github.com/risense-ai/respire/issues/6) | `respire` | `respire#3,#4,#5` | Component Tag releases (`runtime-v*`/`cli-v*`/`client2-v*`), legacy/NPM Fan-Out & updater |
| `CARD-010` | `M2` | [respire#7](https://github.com/risense-ai/respire/issues/7) | `respire` | `respire#1,#3` | Implement OpenAPI 3.1 (`/v1/*`+SSE), route parity tests & `<200`-line legacy shim |
| `CARD-011` | `M2` | [respire#8](https://github.com/risense-ai/respire/issues/8) | `respire` | `respire#4,#5,#7` | Migrate CLI/Client2/MCP to generated SDKs, SSE & Windows HTTP plugin transport |
| `CARD-012` | `M4` | [respire#9](https://github.com/risense-ai/respire/issues/9) | `respire` | `respire#3,#4,#5` | Expand CI guardrails (600-line ratchet, `.unwrap()` ban, Core I/O ban, Zero-CJK) |
| `CARD-013` | `M4` | [respire-resources#4](https://github.com/risense-ai/respire-resources/issues/4) | `respire` | `respire-resources#2, respire#9` | Open-source `apps/core` import & slimming (remove 2,511 dead lines + O(N) `deepen_plan`) |
| `CARD-014` | `M4` | [respire#10](https://github.com/risense-ai/respire/issues/10) | `respire` | `respire#7,#9` | Slim `apps/runtime` (1x SHA-256, non-blocking switch, retire M3 lock, split god files) |
| `CARD-015` | `M4` | [respire#11](https://github.com/risense-ai/respire/issues/11) | `respire` | `respire#8,#9` | Slim `apps/cli` (remove stop/`Paused` gates, split giant files `<600` lines) |
| `CARD-016` | `M4` | [respire#12](https://github.com/risense-ai/respire/issues/12) | `respire` | `respire#8,#9` | Slim `apps/client2` (delete uninstall/NPU/52 host files, drop `go-sqlite3`, merge UI stores) |
| `CARD-017` | `M5` | [respire-resources#5](https://github.com/risense-ai/respire-resources/issues/5) | `respire-resources` | `respire-resources#3` | Build 16 HTML prototypes, shared `rem` tokens & Mock Runtime server |
| `CARD-018` | `M5` | [respire-resources#6](https://github.com/risense-ai/respire-resources/issues/6) | `respire-resources` | `respire-resources#5` | Build black-box E2E suite (Windows 100KB+ UTF-8 & Playwright `en`/`zh` tests) |
| `CARD-019` | `M5` | [respire#13](https://github.com/risense-ai/respire/issues/13) | `respire` | `respire#5`, `respire-resources#6` | Deploy cross-platform `e2e.yml` & Client2 PR automated Playwright UI Preview |
| `CARD-020` | `M6` | [respire-resources#7](https://github.com/risense-ai/respire-resources/issues/7) | `respire-resources` | `respire#9,#13` | Add `respire-process` tests, `evidence-register.yml` & nightly `LESSONS.md` audits (`DONE`) |
| `CARD-022` | `M7` | [respire#128](https://github.com/risense-ai/respire/issues/128) | `respire` | — | Stabilize desktop geometry and float notices (`DONE`) |
| `CARD-023` | `M7` | [respire#129](https://github.com/risense-ai/respire/issues/129) | `respire` | — | Curate ONNX models and implement variant downloads, probe, and safe deletion (`DONE`) |
| `CARD-024` | `M7` | [respire#130](https://github.com/risense-ai/respire/issues/130) | `respire` | `respire#128,#129` | Redesign Models and align the Setup Wizard (`DONE`) |
| `CARD-025` | `M7` | [respire#131](https://github.com/risense-ai/respire/issues/131) | `respire` | `respire#128,#129,#130` | Add Overview status and Models inference and pipeline cards (`DONE`) |

---

## 4. Activating Autonomous Agent Execution

1. Maintainer approves target Milestones (`M1`–`M6`):
   `node process/scripts/respire-process.mjs approve-milestone M1`
2. Any external Agent runs `node process/scripts/respire-process.mjs next` to automatically pick, claim, and execute the next unblocked Issue.
