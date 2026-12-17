# Respire 2.x Memory Deduplication & Write Governance Contract (M14 / #304)

- **Status**: Frozen Phase 0 specification for M15 (`#305`, `#306`, `#307`, `#308`)
- **Tracking**: `risense-ai/respire#302` · **Issue**: `risense-ai/respire#304`
- **Scope Exclusion**: The removed `quality` rerank model is explicitly out of scope and MUST NOT be restored.

---

## 1. Co-Landing & Architectural Boundaries

Per [AGENTS.md](../../AGENTS.md) and [contracts-and-sdks.md](../subsystems/contracts-and-sdks.md), this specification freezes the wire contract, server invariants, and compatibility rollout before M15 implementation begins:

1. **Co-Landing Rule**: Any change to [openapi.yaml](../../contracts/runtime-api/openapi.yaml) MUST land together with regenerated **Rust, Go, and TypeScript** SDKs (`packages/runtime-sdk-*`), Runtime HTTP handlers, and updated shared plugin client adapters ([respire-runtime-client.mjs](../../packages/plugin-runtime-clients/js/respire-runtime-client.mjs)).
2. **Server-Centralized Enforcement**: Deduplication, exact-revision freshness, `retrieval_revision` concurrency checks, and transactional diary aggregation live in Runtime rather than duplicating fragile turn-wide booleans across 12 host plugins.

---

## 2. Canonical Candidate Classification Policy

`remember_candidates` ([operations.rs](../../apps/core/crates/core-ffi/src/business/operations.rs)) and `candidate_report` ([analysis.rs](../../apps/core/crates/core-ffi/src/analysis.rs)) previously diverged on thresholds (`0.45/0.30` vs. `0.50/0.35`) and ranking settings (`feedback::query_settings` passed vs. omitted), while both queried 5 results (CLI presentation separately capped display to 3 at [dispatch_remember.rs](../../apps/runtime/crates/commands/src/engine/parts/dispatch_remember.rs)). M15 MUST unify both paths and `POST /v1/memories` on one authoritative policy:

| Parameter | Authoritative Rule |
| --- | --- |
| **Merge threshold** | `score >= 0.45` (strong duplicate / merge candidate) |
| **Parent threshold** | `0.30 <= score < 0.45` (attachment candidate) |
| **Query & ranking** | Query = intended `content`; apply active `feedback::query_settings` (matching `recall`) |
| **Eligibility** | Active (non-deleted), non-`trivial` entries in target `account` + `space_id` |
| **Result representation** | `ScoredMemory { score: number, entry: MemoryItem }` (sorted descending by `score`) |
| **Page limit & overflow** | `limit = 20` per page; when qualifying matches exceed `limit`, set `truncated: true`, `total_candidates`, and `next_cursor` bound to `retrieval_revision` |
| **Parent bypass removal** | Remove `&& parent.is_empty()` bypass in [dispatch_remember.rs](../../apps/runtime/crates/commands/src/engine/parts/dispatch_remember.rs); supplying `parent` / `parent_id` MUST NOT skip high-similarity candidate interception |
| **Required boundary tests** | `0.30`, `0.35`, `0.45`, `0.50`, `> 5` candidates, and `> 20` paginated candidates |

---

## 3. Wire Contract Specification (M15 Target)

### 3.1 Capability Discovery (`/v1/health`)

Clients MUST negotiate support via `HealthResponse.capabilities` on `GET /v1/health` (never version-string comparisons):
- New capability token: **`memories.create_dedup_gate.v1`**

### 3.2 Deterministic Rejection (`422 Unprocessable Entity`)

When `POST /v1/memories` intercepts qualifying candidates without valid review proof, Runtime returns HTTP **`422 Unprocessable Entity`** (`application/problem+json`) using RFC 9457 `ProblemDetails` with root **`code`** (strictly separated from HTTP `409` used by `memory_write_outcome_unknown`, `idempotency_conflict`, `memory_changed`, and `candidate_set_stale`):

```json
{
  "type": "https://respire.dev/problems/candidate-review-required",
  "title": "Candidate review required",
  "status": 422,
  "detail": "Qualifying merge or parent candidates must be read before creating a new important memory.",
  "code": "candidate_review_required",
  "retryable": false,
  "candidates": {
    "merge": [
      {
        "score": 0.62,
        "entry": {
          "id": "cand-1",
          "title": "Existing rule",
          "content": "Existing rule body",
          "created_at": "2026-12-17T00:00:00Z",
          "updated_at": "2026-12-17T00:00:00Z"
        }
      }
    ],
    "parent": [
      {
        "score": 0.38,
        "entry": {
          "id": "cand-2",
          "title": "Parent topic",
          "content": "Parent topic body",
          "created_at": "2026-12-17T00:00:00Z",
          "updated_at": "2026-12-17T00:00:00Z"
        }
      }
    ]
  },
  "review_session": "rs-019471a2-0000-7000-8000-000000000001",
  "review_proof": "opaque-signed-proof",
  "retrieval_revision": 42,
  "limit": 20,
  "truncated": false,
  "total_candidates": 2,
  "next_cursor": null
}
```

### 3.3 Shared JS Client Secret-Key & Decoding Rules

1. **Avoid `*token` Secret Heuristic Collision**: [respire-runtime-client.mjs](../../packages/plugin-runtime-clients/js/respire-runtime-client.mjs) rejects keys matching `/token$/i` as credential leaks before sending requests. Therefore, the review credential field MUST be named **`review_proof`** (never `review_token`) and the shared client MUST preserve strict credential detection for all ordinary payload fields, with regression tests across all vendored plugin copies.
2. **Structured Problem Decoding**: Update [respire-runtime-client.mjs](../../packages/plugin-runtime-clients/js/respire-runtime-client.mjs) to decode non-2xx `application/problem+json` bodies into structured `RuntimeError` fields (`status`, `code`, `problem`) instead of discarding response bodies into generic `http_error`.

---

## 4. Exact-Revision Review, Idempotency & Concurrency

1. **Canonical Revision Identity**:
   - Use `evidence.record_revision` ([memory_fields.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/memory_fields.rs), [metadata.rs](../../apps/core/crates/memory-core/src/metadata.rs)) as the canonical revision field and guarantee it is always populated on `GET /v1/memories/{memoryId}` ([reads.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/reads.rs)) — for legacy `memory_contract == 0` entries, derive a deterministic revision digest over `(id, updated_at, content, title, parent_id, tags, importance, kind)`.
   - Any mutation to `content`, `title`, `parent_id`, `tags`, `importance`, `kind`, or `deleted` invalidates prior revisions.
2. **Exact-Revision Redemption Protocol**:
   - The `422` response (and CLI/MCP `Pending` response) mints and returns an explicit `review_session` ID alongside `review_proof`.
   - `GET /v1/memories/{memoryId}` accepts `review_session` query param (or `X-Respire-Review-Session` header). Runtime records completed full-body reads keyed by `(review_session, account_id, space_id, memory_id, exact_revision)`.
   - `review_proof` is bound to `(review_session, candidate_ids + exact_revisions, intended_content_hash, account_id, space_id, retrieval_revision, query_settings_hash, model_id)`.
   - Redemption succeeds ONLY if every qualifying candidate (across all pages when `truncated: true` via `retrieval_revision`-bound `next_cursor`) has a recorded completed read at its **current exact revision** under the same `review_session`. Reading revision A then mutating to revision B rejects redemption and requires re-reading B.
   - Dual-channel hosts (`Kimi`, `WorkBuddy`) supporting both HTTP and MCP `memory_show` MUST either record exact-revision MCP readback evidence under the same `review_session` + `review_proof` or route governed writes exclusively through HTTP `/v1/*`.
   - CLI/MCP parity after removing the parent bypass: `rsrs remember` / `memory_remember` returns `Pending` candidates + `review_session` + `review_proof`; `rsrs show <id> --review-session <rs>` and `memory_show(id, review_session=...)` record the readback, and re-invoking `remember` with `--review-proof` / `review_proof` completes redemption.
3. **Idempotency Fingerprint Isolation**: [memory_intent.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/memory_intent.rs) MUST exclude `review_proof` and `review_session` from the durable mutation fingerprint while preserving sensitivity to `content`, `title`, `parent_id`, `category`, `tags`, and fields so renewed proofs replay cleanly without `idempotency_conflict`.
4. **Replay-First & `IndexPending` Fail-Closed**: `intent.replay(store)` in [writes.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/writes.rs) executes before deduplication. `IndexPending` fails closed (`503`, `code: "index_pending"`, `retryable: true`) and is never treated as an empty candidate set.
5. **Commit-Time `(retrieval_revision, query_settings_hash, model_id)` Validation**:
   - Candidate scoring runs outside SQLite `write_transaction`; `retrieval_revision` ([resident.rs](../../apps/runtime/crates/storage/src/transport/local/resident.rs)), `query_settings_hash`, `model_id`, and candidate rows are captured atomically in one read snapshot.
   - Inside `write_transaction`, Runtime revalidates the full **`(retrieval_revision, query_settings_hash, model_id)`** tuple (even when the initial candidate set was empty). Any intervening memory/artifact mutation, `query_settings` change, or model change triggers bounded reclassification or returns `409 Conflict` (`code: "candidate_set_stale"`).

---

## 5. Revision Locks, Parent Precedence & Diary Aggregation

### 5.1 Mandatory Atomic Revision Protection (`PATCH` & `merge`)

- For all governed clients advertising `X-Respire-Dedup-Gate: 1` (and after Phase 4 strict-mode cutover):
  - `PATCH /v1/memories/{memoryId}` MUST supply `expected_revision` (matching the caller's reviewed `record_revision`).
  - Both merge paths — REST ([memory_merge.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/memory_merge.rs)) and CLI/app ([merge.rs](../../apps/runtime/crates/app/src/service/merge.rs)) — MUST supply `source_revisions` covering **every** destructive merge source ID.
  - Missing/incomplete revision maps return `422` (`code: "revision_required"`); any mismatch at commit returns **`409 Conflict`** (`code: "memory_changed"`).
- Legacy non-opted-in callers retain optional revision behavior during transition; restricted background workers unable to supply/verify reviewed revisions MUST defer to `pending`.

### 5.2 Evaluation Precedence, Parent Rules & Diary Aggregation

Runtime evaluates `POST /v1/memories` in strict precedence order:
1. **Mode / Secret / Scope Gates** (`off` / `readonly` / credential check / `expected_scope`)
2. **Governed Extended/Metadata Check vs. Ordinary Diary Routing** (preserving [dispatch_remember.rs](../../apps/runtime/crates/commands/src/engine/parts/dispatch_remember.rs) distinctions):
   - Any write carrying `metadata_patch` or an extended kind (`Hypothesis`, `Reflection`, `SelfNote`) — regardless of `importance`, title, or `diary_mode` — is **NOT** routed to daily diary aggregation and is **NOT** exempt from Section 5.2(3) parent rules or Section 5.2(4) deduplication.
   - Otherwise, when `importance == "trivial"` and non-merge:
     - **Untitled `trivial` in `diary_mode != "verbose"`** -> single-transaction daily diary aggregation (`writes.rs` `write_transaction` with shared transactional helper, no nested `put_diary_checked`), exempt from `parent_id` and deduplication.
     - **Titled or `verbose` `trivial`** -> standalone diary entry (no daily track append), exempt from `parent_id` and deduplication.
3. **Parent Rules** (for `important` writes and any governed write carrying `metadata_patch` or extended kinds `Hypothesis`, `Reflection`, `SelfNote` regardless of `importance`):
   - **Invalid Explicit Parent (Always Reject)**: Any supplied non-empty `parent` / `parent_id` that is missing, ambiguous, deleted, self-referential, or invalid MUST fail (`404`/`422 invalid_parent`) — closing the silent empty-parent fallback in [dispatch_remember.rs](../../apps/runtime/crates/commands/src/engine/parts/dispatch_remember.rs).
   - **Intentional Parent Omission**: Allowed ONLY for (a) empty-library bootstrap (`active_important_count == 0`), (b) operator/policy-authorized `allow_root: true`, (c) `merge` inheriting a surviving source parent ([memory_merge.rs](../../apps/runtime/crates/commands/src/runtime_http/v1/memory_merge.rs)), or (d) legacy CLI/MCP omission (still subject to Section 2 dedup). Governed HTTP writes (including `important`, `metadata_patch`, or extended-kind writes) in non-empty libraries without `allow_root: true` reject omitted `parent_id` with `422` (`code: "parent_required"`).
4. **Deduplication Gate** (Section 2 & 4) unless exempted below.

---

## 6. Exemption Matrix

| Exemption | Eligibility & Authority | Remaining Mandatory Checks | Rejection Behavior |
| --- | --- | --- | --- |
| **`trivial` (ordinary/titled/verbose)** | `importance == "trivial"`, non-merge, no `metadata_patch` / extended kind | Non-empty content, secret/mode/scope checks; ordinary routes to daily diary track, titled/verbose store standalone | `400` / `403` |
| **`merge`** | `POST /v1/memories/merge` or authorized `--merge-ids`; explicit user/operator authorization | All sources & `parent_id` (or inherited parent) valid; `source_revisions` complete and matching | `404` / `409 memory_changed` / `422 revision_required` |
| **`supersedes`** | `importance == "important"` replacing prior decision | Target exists, non-self-referential; Section 5.2 `parent_id` rules still apply | `404` / `422 invalid_parent` |
| **`see_also`** | `importance == "important"` cross-referencing existing entries | Referenced IDs exist, non-self-referential; Section 5.2 `parent_id` rules still apply | `404` / `422` |
| **`force`** | Explicit operator/recovery override only (forbidden as default agent path) | Valid `parent_id` (no orphan creation via invalid parent), scope, and mode checks | `403` / `422` |

---

## 7. 2x2 Client/Runtime Compatibility & Rollout Matrix

- **Opt-In Header**: Upgraded clients send **`X-Respire-Dedup-Gate: 1`** on `POST /v1/memories`, `PATCH /v1/memories/{id}`, and `POST /v1/memories/merge`.
- **Strict-Mode Cutover**: Default Runtime mode enforces `422 candidate_review_required` and mandatory revisions for opted-in requests (`X-Respire-Dedup-Gate: 1`). Global strict mode (enforcing without the header) is enabled only after Phase 4 upgrades all 12 plugins.

| Client \ Runtime | Old Runtime (no `memories.create_dedup_gate.v1`) | New Runtime (`memories.create_dedup_gate.v1` advertised) |
| --- | --- | --- |
| **Old Client** (no `X-Respire-Dedup-Gate: 1`) | Legacy direct write | **Safe Transition**: Legacy behavior preserved until Phase 4 strict-mode cutover, preventing old clients from misclassifying `422` as an unknown write. |
| **New Client** (checks `/v1/health` & sends `X-Respire-Dedup-Gate: 1`) | **Degraded Mode**: Legacy `POST /v1/memories/candidates` (`limit=5`, `0.50/0.35`, no `query_settings`) CANNOT certify full `0.45/0.30` coverage; client performs best-effort candidate `show` checks for interactive foreground writes and **defers automated background `important` writes to `pending`**. | **Full Governance**: Enforces `422 candidate_review_required`, `review_proof`, `retrieval_revision`, and `expected_revision`/`source_revisions`; client cleanly separates `422` rejection, committed replay, `409 idempotency_conflict`, `409 memory_changed`, `409 candidate_set_stale`, and `409 memory_write_outcome_unknown`. |
