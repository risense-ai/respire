# Runtime library ledger at #359

Each row assigns every listed column to one Runtime custodian and retention rule.
Order is physical within each table. A question mark means SQLite omits NOT NULL,
including INTEGER PRIMARY KEY (rowid allocation on null insert). A nullable TEXT
primary key is no license to synthesize missing identity. Preserve SQL NULL,
empty strings, JSON null, array order, blob bytes and the original key separately.
The verifier also compares full schema SQL including defaults, indexes, uniqueness,
checks, references and trigger bodies against the digest-pinned v0 witness.

## Content lifetime

At #359 the sealed body holds the business values. The common catalog below
uses the candidate retention rules for conversion and live content. The shipped
SQL in storage/src/transport/local has three distinct outcomes.

- Both local helpers in entries.rs remove core_artifacts, empty ciphertext,
  nonce, embedding_enc, title, content_head, tags, project and computer, and set
  embedding to NULL. Both retain id, user, parent_id, created_at, importance,
  device, modified_by and all seven Review columns, plus any historical columns.
- Manual clear_entry_rows also empties kind, resets recall_count to zero, sets
  dirty=1 and stamps updated_at. scoped_metadata.rs purge_memory_exact sets
  deleted in that update. purge_entry calls forget first and preserves the
  resulting deletion bit, so a soft delete and clear can capture two operations.
  Updating deleted to 1 also clears chunks and retrieval generations.
- auto_purge_old calls purge_content for deleted rows with nonempty ciphertext
  and updated_at strictly before the cutoff. It preserves kind, recall_count,
  deleted, dirty and updated_at. It does not update deleted to retrigger retrieval
  cleanup. On a dirty row the ciphertext change fires sync_capture_update even
  during expiry. A clean row produces no capture.
- Winning remote empty tombstones skip hydration. V1 sync/history.rs apply_legacy
  uses put_synced with LWW and dirty-tie protection. V2 sync.rs applies eligible
  heads through put_inner_policy after pending and diary guards. Both upsert in
  local.rs with dirty=0, so there is no capture. The incoming envelope replaces
  the old one with embedding_enc cleared. Skipped fields supply defaults including
  empty kind, parent and device and default metadata. An existing recall_count
  survives. The upsert can reuse embedding only for identical ciphertext.
  Deleted updates clear chunks and generations, and store_artifact removes artifacts.

The #371 candidate requires one clearing rule for manual purge, remote empty
winners and due expiry, independent of ciphertext presence. Clear live business
values, projections, legacy tuples and derived data. Preserve minimal tombstone
and ordering evidence plus separately owned history. Only a bound manual purge
should enqueue a new effect, once. Soft deletion keeps restorable content.

## Common catalog

| Table | Columns | Owner | Authority and retention |
| --- | --- | --- | --- |
| memories | id? user | Storage | Object identity and routing owner through tombstone lifetime. |
| memories | ciphertext nonce embedding_enc | Vault | Sealed body and optional legacy vector evidence. Preserve exact tuple through conversion, freeze on edit, clear live tuple on purge or due expiry. |
| memories | updated_at deleted | Sync | Outer LWW time and tombstone bit survive content clearing. |
| memories | kind tags title project computer | Memory | Payload projections promoted from authenticated full values until content clearing. |
| memories | embedding? | Retrieval | Local vector bytes, absent without vector. Preserve on migration, clear with content. |
| memories | created_at | Memory | Inner creation string through content lifetime. |
| memories | dirty | Sync | Pending head flag until matching delivery or reconciliation. |
| memories | parent_id | Memory | Payload tree edge until clearing, empty root. |
| memories | content_head | Search | First 500 Unicode scalar values, regenerate from body on mutation and clear with body. |
| memories | recall_count | Recall | Local hit counter retained across migration and sync, never a content revision. |
| memories | importance device modified_by | Memory | Payload grading, first device and last editor through content lifetime. |
| memories | memory_contract summary? source_refs valid_until? review_at? artifact? verification? | Review | Payload metadata projections promoted as a unit until content clearing. See payload ledger for typed JSON. |
| memory_chunks | memory_id seq embedding | Retrieval | Ordered local vectors. Keep on conversion, delete on source deletion or removal. |
| core_artifacts | memory_id model source artifact | Core storage | Private model and provenance keyed bytes. Preserve on conversion, invalidate on replacement and purge. |
| meta | key? value | Storage | Scoped string register. Preserve all keys including unknown entries until owning subsystem updates or removes them. |
| retrieval_generations | memory_id model source embedding chunks | Retrieval | Derived vector and chunk blobs by source and model. Rebuild from valid sources, clear on delete. |
| retrieval_revision | singleton? revision | Retrieval | Resident cache generation, rebuild with cache. |
| retrieval_changes | memory_id? revision | Retrieval | Latest per-object cache invalidation including removals, rebuild with cache. |
| review_history | seq? entry_id record_revision action actor happened_at previous_verification? next_verification? previous_review_at? next_review_at? reason? | Review | Keep ordered decisions and nullable before/after evidence independently of live metadata. |
| access_grants | id? label root_id token_hash created_at revoked | Access | Local authorization, revoke on root loss. Keep in private rollback only, strip portable copies. |
| query_log | id? ts_unix ts query project scope candidates candidate_scores adopted good_ids bad_ids request_id? | Recall | Private query history including ordered JSON ID and aligned score arrays and optional request deduplication. Keep with feedback. |
| query_feedback | query_log_id memory_id good source marked_at revision | Recall | Keep keyed human, model or task outcome verdict with query and revision. |
| recall_pairs | a b n | Recall | Preserve ordered pair counts under a < b. |
| skill_runs | id? skill_id status note ts_unix | Skills | Preserve private execution history and notes. |
| entry_audit | seq? entry_id action title_head content_head actor ts | Audit | Retain event evidence including title and 200-character body prefix independently of live purge. |
| witness_log | schema_version library_id seq? ts action entry_id previous_entry_id before_digest? after_digest? prev hash | Witness | Retain original versioned chain and library identity. Absent side of create/delete has NULL digest. Continue from verified prefix. |
| sqlite_sequence | name? seq? | SQLite | Preserve AUTOINCREMENT high-water marks across row deletion. |
| sync_base | id? rev | Sync | Last known object base, invalidate on reset. Absence means unknown. |
| sync_outbox | seq? op_id id base_rev? parent_op_id? user ciphertext nonce embedding_enc updated_at deleted state | Sync | Immutable ordered captured version, nullable unknown base and optional predecessor. Keep pending bytes and lineage until terminal and unreferenced. |
| sync_inbox | epoch rev id status op_id? wire decode_error | Sync | Received StoredMemory JSON with optional operation and decode reason. Preserve unresolved or unreadable history and dependencies. |
| sync_remote_heads | id? rev wire op_id? decode_error | Sync | Current remote evidence until supersession or archival at reset. Empty wire requires inbox backfill. Empty error means no recorded failure. |
| sync_conflict_analysis | epoch rev kind head_rev reason | Conflict | Preserve classification while inbox version retained. |
| sync_recovery_intents | epoch conflict_rev head_rev op_id | Recovery | Keep idempotent restore identity through retry and reset. |
| sync_resolution_outbox | epoch conflict_rev action expected_head_rev restore_op_id? | Conflict | Keep decision and optional restore dependency until disposition or invalidation of stale binding. |
| sync_resolutions | epoch conflict_rev seq id action head_rev restore_op_id? processed_at | Conflict | Preserve immutable terminal resolution history including optional restore linkage. |

## Additional shapes

| Table | Columns | Owner | Authority and retention |
| --- | --- | --- | --- |
| diary_sources | id? source | Diary | Rebuild private source fingerprints from active diary entries. |
| diary_artifacts | id? source_id generation artifact | Diary | Rebuild private fragment bytes by source generation and invalidate on content loss. |
| snapshot_key_check | singleton? nonce ciphertext | Backup | Archive authentication sentinel retained with snapshot until verified restore or disposal. |

## Historical variants

| Table | Column | Conditional trigger | Owner | Retention |
| --- | --- | --- | --- | --- |
| memories | when_to_use? | memory_revision_when_to_use_update | Memory | Preserve the original with the legacy row. |
| memories | superseded_by? | memory_revision_superseded_by_update | Memory | Require agreement with authenticated payload before reuse. Recover on mismatch. |
| query_log | hit_ids? | none | Recall | Keep original IDs and backfill missing candidates once. |
| query_log | hit_scores? | none | Recall | Keep aligned scores and backfill missing candidate_scores once. |

The synthetic variant uses nullable TEXT. Preserve actual legacy nullability.
local/schema.rs installs each memory trigger only for its column and rotates
CAS on null-safe changes. Both query columns must be present together or absent.
Older sync_remote_heads may lack wire, op_id and decode_error. Add their declared
defaults and recover matching inbox evidence by epoch, revision and id.

## Trigger effects

| Names | Owner | Effect and lifetime |
| --- | --- | --- |
| clear_deleted_retrieval clear_removed_retrieval | Retrieval | Delete chunks and retrieval generations on deleted update or physical removal. |
| memory_metadata_gate_insert memory_metadata_gate_update | Review | Reject gated metadata changes including replacement, preserve defaults while disabled. |
| memory_metadata_revision_update | Review | Rotate local CAS on any of the seven null-safe metadata changes. |
| revoke_deleted_root revoke_removed_root | Access | Permanently revoke grants for deleted or removed roots. |
| audit_mem_insert audit_mem_update audit_mem_delete audit_mem_restore audit_mem_purge | Audit | Append create, title/head/parent edit, soft delete, restore and physical removal events. Delete uses old content. |
| memory_revision_insert memory_revision_update memory_revision_delete | Storage | Rotate local CAS on object insert, source change or removal. Exclude dirty, vector fields and recall count. |
| memory_revision_head_insert memory_revision_head_update memory_revision_head_delete | Sync | Rotate same CAS on remote head insert, id/rev/wire/error change or removal. |
| witness_source_insert_v1 witness_source_update_v1 witness_source_delete_v1 | Witness | Append hash-linked evidence for source including embedding_enc, excluding local counters, vectors and separate metadata projections. |
| sync_capture_insert sync_capture_update | Sync | Dirty insert or dirty change of ciphertext, nonce, outer time or deletion captures one operation, current base and last pending parent, with empty embedding_enc. |
| retrieval_memory_insert retrieval_memory_update retrieval_memory_delete | Retrieval | Advance resident revision and mark touched memory, even on bookkeeping updates. |
| retrieval_artifact_insert retrieval_artifact_update retrieval_artifact_delete | Retrieval | Advance resident revision and mark touched artifact owner. |

The standalone sync_schema.sql backfill captures dirty rows lacking a pending
match on id, ciphertext, nonce, updated_at and deleted with NULL base and parent.
Avoid firing this or capture on conversion. Witness and revision checks currently
see long-tail edits via ciphertext. A structured body requires direct coverage.

## Register and cleanup boundaries

Storage keeps memory_revision_v1 as local CAS. Witness keeps witness_library_id_v1
as library identity. Review gates writes with memory_metadata_v1_enabled.
Sync owns sync_cursor, sync_v2_epoch, sync_v2_cursor, sync_v2_snapshot_cursor,
sync_v2_snapshot_until, sync_v2_snapshot_done, sync_v2_resolution_support,
sync_v2_resolution_cursor and sync_storage_checkpoint_pending. Preserve each
checkpoint until its own page commit, negotiated reset or maintenance completion.
Retrieval keeps retrieval_model, active embedding.active.selection.v1 and
embedding_pending_selection_v1 through model switch. Preserve selection JSON
including resource digests, backend options and keyring references as local state.

## Local register payloads

Keep these private records byte-for-byte across conversion. Options marked ? can
be null or missing on legacy input. Preserve nested JSON and unknown values as
evidence even where typed admission rejects them. None is a sync request.

| Source under Runtime crates | Type | Fields | Owner and retention |
| --- | --- | --- | --- |
| commands/src/runtime_http/v1/memory_intent.rs | WriteReceipt | operation_id idempotency_key? fingerprint outcome memory_id record_revision committed_at parent_id snapshot | HTTP keeps v1_memory_receipt_ by operation digest with optional v1_memory_key_ digest to ID mapping for idempotent replay. |
| app/src/diary_candidate.rs | CandidateManifest | sources | Diary keeps diary_candidate_manifest_v1: by generation digest through candidate rebuild. Missing sources defaults empty. |
| app/src/diary_candidate.rs | SourceManifest | source count ids_digest | Diary source map value, invalidate with generation. |
| core-sdk/src/profiles.rs | Selection | model backend engine variant? profile backend_profile generation | Model switch keeps active and pending selections. Missing generation defaults empty. |
| core-sdk/src/profiles.rs | ModelProfile | id embedding onnx weights? tokenizer? companions isolate_engines | Model switch preserves arbitrary embedding and onnx JSON and ordered resources. Defaults null onnx, empty companions and false isolation. |
| core-sdk/src/profiles.rs | Resource | path sha256 size download? | Model switch preserves resource identity for selection lifetime. |
| core-sdk/src/profiles.rs | BackendProfile | id backend native? provider? protocol? endpoint? keyring_service? keyring_account? | Model switch preserves backend routing and aliases with selection. |
| core-sdk/src/profiles.rs | NativeProfile | provider device_id? provider_options | Model switch retains per-provider string map, default empty. |
| app/src/metadata_gate.rs | EnableReceipt | enabled deployment backup | Review retains activation evidence across disable. |
| app/src/snapshot.rs | Manifest | schema_version id created_at note database_sha256 bytes entries source_library account_fingerprint sqlite_user_version database_schema_sha256 sdk_version sdk_abi model witness_head? witness_count? witness_intact? witness_problem? | Backup owns memory_metadata_v1_backup evidence for the activation generation. |
| protocol/src/metadata_control.rs | HostMetadataResult | original outcome details | Review keeps memory_metadata_v1_control_ by operation ID for replay. |
| protocol/src/metadata_control.rs | HostMetadataOperation | schema_version operation_id key installation_root profile identity intent fingerprint | Review preserves original control binding with result. |
| protocol/src/metadata_control.rs | HostMetadataIdentity | account_id? session_sha256? | Review preserves identity with original operation. |
| protocol/src/metadata_control.rs | MetadataDeploymentReview | operator upgraded_writers disconnected_old_clients reconciled_offline_writes | Review retains written explanations with controlled enable. |

memory_business.rs replay opens the immutable StoredMemory snapshot using the
separate parent_id. The public receipt omits snapshot, parent_id and fingerprint.
Do not substitute a mutable head for that historical result. Preserve readable
replay semantics when retiring ordinary Vault reads. Model switch owns pending
task embedding_pending_task_v1 (id and phase) until cancellation or publication.
Review owns mode memory_metadata_v1_mode and memory_metadata_v1_deployment
(mode isolated or controlled_writers with all_writers_upgraded,
old_clients_disconnected and offline_writes_reconciled). Intent kind is enable
with mode and optional deployment_review, or disable. Enable details include
receipt, deployment_review, deployment_assurance and old_client_access_enforced.
Disable details retain enabled, mode, metadata_retained and sync_isolation_retained.

## Sync retention

In local/sync.rs prune_sync_history excludes pending children and restore references
before reclaiming applied, rebased, inbox-backed conflict or matching legacy rows.
Inbox pruning excludes queued decisions and linked outgoing versions. Eligible
cases are decoded applied history with head evidence safe, redundant reset copies
and resolved versions. Analysis expires after inbox removal. Preserve all sets
during conversion. Unbound legacy queues remain per-space local history. Bound
pending rows may already have been sent. Preserve exact bytes across ordinary retry.
First V2 negotiation with a legacy-confirmed parent and pending child, and explicit
snapshot reset, rebuild pending identities in order with unknown bases and same-id
replacement parents. Preserve original ancestry and reject stale acknowledgements.
A changed known epoch requires recovery. Defer new identity decisions to #376.
