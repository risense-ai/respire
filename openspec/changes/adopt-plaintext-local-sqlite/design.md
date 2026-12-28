## Context

At #359, protocol/src/lib.rs defines StoredMemory with serializable ciphertext and skipped local projections. crypto/src/engine.rs seals PayloadV2 and derives a 500-character head. storage/src/transport/local/sync_schema.sql copies sealed rows on writes and backfills dirty rows. local/sync.rs uses envelope equality for pending guards, cleanup and acknowledgements. app/src/sync.rs negotiates V2 and V1. app/src/transport/remote.rs includes the V1 single-record fallback. Replacing encrypted strings with text at any of these sites could send content to the server.

## Goals / Non-Goals

Make the entire local library usable offline. Keep the deployed cloud contract and old-client service. A known older reader may continue using its own encrypted library. Sharing a converted writable file across binary generations is outside the contract. Retain one production write path per format transition. Avoid a permanent dual-write mode.

## Decisions

### Structured authority

Reuse the existing memories table. Provide one conversion between local rows and the existing typed payload. Keep unknown wire values round-trippable even when Core uses a normalized classification. Distinguish absent, null and empty wherever the existing payload does. Never flatten private account material into business tables.

| Source at #359 | Target authority | Check |
| --- | --- | --- |
| Envelope id, user, updated_at, deleted | Existing row identity, routing owner, wire time and tombstone | Preserve outer values separately from differing payload values |
| Payload title, content, kind, tags, project, computer | Existing full-value columns plus content TEXT | Raw kind and comma-delimited tags survive. Derive content_head from content |
| Payload user and updated_at | Distinct payload columns when envelope and business values differ | Round trip divergent fixtures |
| Parent, created_at, importance, device, modified_by | Existing columns | Preserve empty parent and time strings |
| Emotion, supersedes, superseded_by, see_also | REAL, two scalar identifiers and ordered JSON list | Round trip f32 and relationships |
| MemoryMeta and unknown_fields | Reuse lossless existing metadata columns and store unrepresented extensions in JSON | Preserve unrecognized nested values without a second editable payload |
| Local embedding, chunks, artifacts, counts | Existing local tables and columns | Keep bytes and ownership. Rebuild only derived retrieval and diary caches |
| Legacy ciphertext, nonce, embedding_enc | Preserved historical evidence on converted rows | Exclude from ordinary reads and all new local authority |
| Local operation identity | Prefer existing scoped operation identity, subject to #376 | Separate from global memory_revision_v1, sync_base and arrival cursor |

Before adding a column, #362 and #368 document its source, owner, null and unknown semantics, lifetime, and why an existing column or deterministic projection cannot represent it. The table above describes logical values. Store each business fact once. Recompute only derived projections. Keep PayloadV2 transient for encoding and decoding. Preserve original ciphertext and nonce columns on upgraded rows as read-only evidence of their legacy version per AGENTS.md. During conversion preserve the tuples exactly. Later explicit purge or eligible content expiry clears the corresponding live tuple under the existing lifecycle contract. Never refresh them on local edits or infer present ownership or current content from their presence. They remain under the shipped retention contract. Dropping the columns or changing the retention policy requires a separate reviewed compatibility change. The pre-upgrade backup remains a distinct recovery generation.

Publish memory_entries with ordered id, title, content, kind, tags, project, importance, parent_id, created_at, updated_at for active rows. External readers use SQLite mode=ro on an accessible live database or a consistent backup. A live WAL reader needs compatible shared-memory access. Runtime remains the owner of writes, witness functions, invalidation and supported imports. First-party CLI and Client2 use HTTP or MCP.

### Deletion, purge and expiration

Use the existing lifecycle contract on both freshly created and migrated rows. Keep soft deletion reversible until purge. Hide it from active reads, retain restorable content and record the tombstone. A valid restore reactivates it once. Distinguish an authenticated deleted body from a protocol-defined empty tombstone.

For permanent manual purge, application of a winning remote empty tombstone and age-based cleanup of due deleted rows, use one content-clearing rule. Determine eligibility from the structured lifecycle and retained content, never solely from ciphertext presence. Remove live business fields, extensions, content head, old ciphertext, nonce, embeddings, chunks and derived artifacts. Invalidate recall and diary projections. Preserve the minimal tombstone, ownership and ordering required by the existing protocol. Keep non-due controls intact. A repeated manual purge succeeds without a second content event. Ordinary restore returns 404. Reopen, search and index rebuild must never resurrect content from stale columns or caches.

Witness must distinguish a soft delete from a purge even when old ciphertext was already empty. A bound manual purge emits the existing empty-tombstone effect. Applying remote purge or local expiry creates no user edit or upload echo. Protect newer pending edits. Keep only the separately required immutable retry, conflict, audit and backup evidence under the frozen retention rules. Such evidence cannot feed ordinary restore or visible local reads. Test clearing on isolated structured fixtures at M21, transport and queue behavior at M22–M23, then on actually converted copies at #397.

### Local lifecycle

Derive local availability from the selected store and its owner scope. Track cloud session and sync key availability independently. Fresh and migrated libraries open without keyring activity. Only a legacy migration, cloud work or explicit encrypted restore requests factors. Legacy locked, unsupported and damaged states remain distinguishable. Advertise capabilities via OpenAPI and generated SDKs. Preserve older host admission, LAN authentication, owner checks and CLI envelopes.

Keep unbound edits local. On explicit first binding, establish account and space identity, fetch remote heads, reconcile collisions and enqueue eligible local versions exactly once. An unbound edit creates no cloud queue entry. Existing device-only pending history remains scoped and ineligible for transmission, even after conversion. Follow the [space handoff](migration.md#device-space-handoff) before first binding. First bind uses the current eligible heads and a stable generation boundary so concurrent edits are neither skipped nor duplicated. Retain pending edits while an existing binding is offline. On logout cancel scoped workers and revoke cloud credentials without deleting rows. Validate account, space and generation again before applying results. A new login cannot retarget another binding's queue. Replace key-based local ownership proofs only with verified persisted binding evidence. Ambiguous legacy ownership requires recovery.

### Durable edits

Decide edit identity in #376 before #375. First test a scoped op_id with the existing sequence or durable head reference. Test equal timestamps, A → B → A, deletion and recreation, interrupted acknowledgement, restart and pre-binding use. Add a per-object revision only if an observed failure cannot be resolved with existing identity. Document one mapping from the local head to its pending effect. Never use a timestamp, full body, ciphertext, global invalidation token or server cursor as the sole edit identity.

Use one transaction and one capture mechanism per eligible mutation. Preserve each required historical version, tombstone, op_id, parent and base. Pulls, conversion, cache maintenance and receipts never enqueue user changes. A model edit invalidates derived data even when only text beyond the head changes. Version the witness input and link the first new event to the preserved prior chain. Keep the current audit prefix verifiable.

| State | Minimum retained material | Exit condition |
| --- | --- | --- |
| Unbound | Local authority and existing local history | Explicit verified binding reconciles eligible heads |
| Bound, never sent | Immutable version, preferably by reference to existing immutable data | Keep each required edit. No coalescing without #363 proof that history, ordering and recovery are identical |
| Prepared or possibly sent | Original envelope and operation identity, plus any locally required readable history | Terminal result and no outstanding retry obligation |
| Rejected, conflicted or undecodable | Exact original and relevant remote evidence, reason and recovery references | Verified resolution and release of all history obligations |
| Confirmed | Only required lineage and retained history | Existing cleanup can reclaim unreferenced queue copies |

An editable head cannot serve as the snapshot of an older edit. Count persisted bytes before and after cleanup. Keep readable local versions independent of Vault. Avoid a new queue, compression layer or daemon unless a measured gap survives reuse of existing mechanisms.

Prepare an encrypted envelope once under the correct binding. Commit it before sending, with a conditional claim on the pending operation. Concurrent workers use the committed winner. Release SQLite locks before network I/O. Size by sealed bytes including the actual request framing and existing batch allowance. Keep the 1 MiB batch ceiling and any lower negotiated limit. Oversized single items stay local with a visible failure, never a fabricated acknowledgement. Reuse the exact stored bytes on retry. Bind receipts to the captured operation. Clear dirty only if it remains the visible revision and no newer operation is pending. Keep conflicts and recovery intents until resolved. V1 has no new server idempotency field. Reconcile via its existing LWW and refetch semantics. Prove convergence for V1 and operation idempotency for V2.

### Identity across protocol transitions

Migration and ordinary retries preserve identity, sequence, bases, parents and sealed bytes. An intact pending operation with unknown delivery is potentially sent. Do not refuse it solely for lacking a sent flag. Reconcile using the negotiated protocol.

Respect the two existing requeue boundaries in local/sync.rs. On first V2 negotiation, only a pending child of a legacy-confirmed parent triggers the existing pending-set rebuild. A changed known epoch requires explicit recovery and preserves edits until then. Explicit snapshot reset also rebuilds pending identities, archives recoverable heads, resets bases and cursors and invalidates stale resolution bindings while keeping history and recovery intent identities.

Within the existing transaction preserve original lineage, allocate fresh op_ids with unknown bases for replacements in prior order and reconstruct parent links only between replacement operations for the same object. Prove the old-to-new correspondence using scoped ordered evidence. Do not add a mapping table without a reproduced gap. Recheck the finite upload boundary. Restart after the committed transition must not requeue again just because of reopening. Ignore stale receipts for replacement purposes. Require no orphan, dropped edit or duplicate effective change after reconciliation.

### Network boundary

Share an internal sealed record across version-specific serializers. Freeze each request against app/src/transport/remote.rs and storage/src/transport/protocol.rs at #359.

| Endpoint | Existing serialized form |
| --- | --- |
| V1 /push | PushReq with id, ciphertext, nonce, embedding_enc fixed to the empty string, updated_at and deleted. Omit user. |
| V1 /push/batch | items array of the same PushReq. A 404 falls back to /push with the same field set. |
| V2 /v2/push/batch | epoch and items with op_id, base_rev, parent_op_id and blob. The blob retains id, user, ciphertext, nonce, embedding_enc, updated_at and deleted. |

Routing identity, times, size, deletion and revision information remain observable. All business fields including titles, links, tags, diary, metadata and vectors stay private. Preserve existing empty tombstone handling. Continue existing Vault v1–v4 derivation, namespace selection, AES-GCM, nonce rules and marked or unmarked envelopes. Never reuse a nonce for a different payload under the same key.

For V2 commit raw inbox evidence, heads, decode status and page cursor together. Apply authenticated content only to the correct space. Preserve undecodable remote versions for replay. V1 aborts the entire failed fetch transaction and keeps its prior cursor. Preserve the existing refetch path. A V2 epoch cannot silently downgrade. History restore uses the same outbound converter. Test every fallback and error path, including logs and backup sinks.

### Receipt and failure semantics

| Case | V1 | V2 |
| --- | --- | --- |
| Invalid item during pull | Roll back the whole fetch and cursor, then retry from the previous cursor | For a valid page with an undecodable payload, durably retain wire, reason and remote head as applicable in the same commit as the cursor. Do not displace visible valid content. Invalid page structure or failed transaction advances nothing |
| Terminal response | Match ordered replacement flags and exact count. A false flag consumes only that attempt, preserves rejected evidence and requires winner refetch | Validate count, op_id and allowed status against the request. An applied receipt confirms that operation. A saved conflict retires its upload and preserves recoverable versions |
| Missing or malformed reply | Keep unresolved work, refetch and reconcile LWW before retry. No server idempotency assumption | Keep pending identity and exact sealed bytes for replay. Expect one effective operation |
| Concurrent edit | A terminal response may clear dirty only for the matching current head without newer pending work. Interrupted refetch must resume on restart | Apply the same current-head rule. Duplicate or stale receipts cannot retire another edit |

For both protocols a rejection or conflict is distinct from successful delivery. For V1 keep the local rejected version recoverable even when refetch selects a remote winner. If the baseline cannot represent a required recovery outcome, hold the candidate and record the gap. No new server state is assumed.

### Simplicity and performance

Reuse the existing transaction, backup, crypto, protocol and credential implementations. Remove retired branches alongside replacements. Each exception requires an observed failing case. Avoid duplicate encoders, speculative abstractions and full-table work on interactive writes. Preserve #359 scoped metadata, generation-aware light snapshots and sanitized 503 telemetry. Do not hold reader locks over conversion or network waits.

## Risks / Trade-offs

Plain files and backups expose content to local readers. Disclose the boundary on first conversion. An immutable queue consumes disk while offline. Measure growth and prune only confirmed versions with no recovery references. Unknown fields may be discarded by older writers. Exercise a real old edit and reparent after a new write. Require exact preservation or a visible conflict with the complete original retained before loss. Silent loss blocks release even if a backup exists.

## Migration Plan

Follow [migration.md](migration.md). Keep changes in isolated fixtures until the final release decision. Land adapters before switching their callers and remove transitional wiring at cutover. Keep the legacy decoder for import, historical envelopes and verified rollback.

## Open Questions

M20 pins the supported shipped binary list, test server image, accepted field mappings and performance bounds. Missing evidence holds that gate. No server change is assumed or authorized.
