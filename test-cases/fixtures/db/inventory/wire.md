# Stored values and sync adapters at #359

## PayloadV2

Each row maps a protocol/src/lib.rs field to one logical destination. The candidate assigns
these values to Memory through active use and soft deletion. See the [shipped
clearing paths](catalog.md#content-lifetime) for #359. Clear live values on permanent
purge, remote empty winner or eligible expiry. Retained history belongs to the
separate immutable version in the catalog. Keep the original sealed tuple as
read-only evidence until live clearing. A legitimate empty tombstone has no body.
Absent strings marked required and explicit nulls for non-options fail decoding.
Preserve empty strings and unmodified Unicode. Compare authenticated raw JSON as
well as typed reads, since serde defaults can collapse original distinctions.

| Field | Rust type | Destination | Representation and reason |
| --- | --- | --- | --- |
| supersedes | String | supersedes | Add scalar target ID. Parent and reverse link cannot identify this edge. Absent defaults empty, omitted when empty. |
| superseded_by | String | superseded_by | Reuse verified historical column where available, otherwise add scalar. Reverse lookup fails for dangling or asymmetric edges. Same empty rule. |
| see_also | Vec<String> | see_also | Add JSON array. No ordered relation column. Preserve duplicates. Missing defaults empty, omitted when empty. Legacy comma string splits, trims and drops empty parts on typed read. |
| kind | String | kind | Required raw spelling. PayloadV2 serde preserves unknown strings. Engine open rejects unknown kinds. |
| tags | String | tags | Required comma text. Preserve whitespace, duplicates and separators. |
| title | String | title | Required full title. |
| content | String | content | Add full TEXT. Distinct tails after character 500 share a head. Neither vectors nor audit prefixes recover them. |
| user | String | payload_user | Add required inner string. Import can disagree with routing user. |
| computer | String | computer | Required original host. |
| project | String | project | Required original project. |
| created_at | String | created_at | Required creation string without date normalization. |
| updated_at | String | payload_updated_at | Add required inner time. A later envelope tombstone can retain the earlier body time. |
| emotion | f32 | emotion | Add REAL. No existing continuous intensity, importance cannot derive it. Missing means -1, preserve zero and f32 precision. |
| parent_id | String | parent_id | Absent defaults to empty root. |
| importance | String | importance | Absent defaults normal. Preserve important, trivial diary and legacy raw values. |
| device | String | device | Absent defaults empty, first-write device. |
| modified_by | String | modified_by | Absent defaults empty, last editor. |
| metadata | MemoryMeta | flatten | Reuse seven Review columns below. No independent editable metadata document. |
| unknown_fields | ExtraFields | extensions | Add residual JSON object only for otherwise unrepresented top-level keys. Fixed columns cannot encode future keys. Missing map defaults empty, explicit null members survive. |

## Encrypted metadata

Review owns these fields for the same lifetime as content. Top-level names map
one-to-one to memories. All-default MemoryMeta emits no keys. Otherwise all seven
serialize, with explicit nulls for absent options. Missing contract defaults 0,
missing source_refs defaults [], explicit null for either is invalid. Preserve
ordered JSON for source_refs and nullable JSON objects for artifact and verification.
These are distinct from opaque core_artifacts. Each nested unknown_fields is a
flattened map of arbitrary JSON values retained **inside that object**. Preserve
null versus empty versus missing keys in raw evidence. An absent or null Option
reads as None. Other nested fields are required. Evidence.kind selects the variant.
ConfirmerKind is human or trusted_host. RequestScope is transient query input.

| Type | Fields in declaration order | Stored location |
| --- | --- | --- |
| MemoryMeta | memory_contract summary source_refs valid_until review_at artifact verification | Existing columns |
| SourceRef | id revision required unknown_fields | source_refs[] |
| Artifact | path repo commit purpose unknown_fields | artifact, all four named strings optional |
| Verification | record_revision claim scope evidence method confirmed_by confirmed_at unknown_fields | verification |
| Scope | project device version from until unknown_fields | verification.scope, all five named strings optional |
| Evidence.memory | id revision unknown_fields | verification.evidence[] |
| Evidence.user | locator revision unknown_fields | verification.evidence[] |
| Evidence.primary | locator revision unknown_fields | verification.evidence[] |
| Evidence.run | locator revision unknown_fields | verification.evidence[] |
| ConfirmedBy | kind id event_id unknown_fields | verification.confirmed_by |

In crypto/src/engine.rs both open and hydrate_local call payload_kind. Contract
zero trims and lowercases for lookup. Other contracts use the exact spelling.
Both reject unknown kinds with unsupported_metadata. After successful validation
hydrate_local projects the raw kind. validate_metadata calls validate_extra_fields
and can reject extensions on edit or reparent. Hold any lossy overwrite and
preserve the original for recovery.

## StoredMemory

| Mode | Fields | Mapping |
| --- | --- | --- |
| wire | id user ciphertext nonce embedding_enc updated_at deleted | Same-name outer columns. Stored JSON in heads and inbox, V1 pull and V2 blob. |
| skip | local_kind local_tags local_title local_project local_computer local_embedding local_parent_id local_created_at local_content_head local_recall_count local_importance local_device local_modified_by | Strip local_ for catalog destination. Embedding is optional bytes. |
| skip | local_chunks local_artifact local_meta | memory_chunks, core_artifacts, seven Review columns respectively. |

## V1 and V2 types

Source V1 is app/src/transport/remote.rs. Source V2 is storage/src/transport/protocol.rs.
Question marks denote Option with JSON null, not an omitted output key. Requests
are transient projections of the scoped queue or cursor. Retain responses only
through the catalog owners below. No business value travels outside ciphertext.

| Source | Type | Fields | Meaning and owner |
| --- | --- | --- | --- |
| V1 | PushReq | id ciphertext nonce embedding_enc updated_at deleted | Sync selects captured values, always empty embedding_enc and no user. |
| V1 | PushReply | replaced | Single LWW result. |
| V1 | BatchPushReply | replaced | Ordered boolean array matched to attempted versions. |
| V1 | PullReply | blobs cursor total alive | StoredMemory array, missing numeric values default zero. Sync commits cursor with apply, counts feed status. |
| V1 | BoolReply | deleted | Forget result. |
| V1 | MaxReply | max? | Optional high time. |
| V1 | CountReply | count | Transient count. |
| V2 | Capabilities | protocols epoch push_items push_bytes conflict_resolution | Negotiation, missing resolution support defaults false. Sync persists epoch and support. |
| V2 | Resolution | seq conflict_rev id action head_rev restore_op_id? processed_at | sync_resolutions under page epoch. |
| V2 | ResolutionDecision | conflict_rev expected_head_rev action restore_op_id? | sync_resolution_outbox decision. |
| V2 | ResolveRequest | epoch items | Array of ResolutionDecision under current epoch. |
| V2 | ResolutionResult | conflict_rev outcome resolution? | Match decision and optional Resolution. |
| V2 | ResolveReply | results | Array of ResolutionResult. |
| V2 | ResolutionPage | epoch cursor until has_more resolutions | Resolution array and distinct resolution checkpoint. |
| V2 | Operation | op_id base_rev? parent_op_id? blob | sync_outbox ancestry and StoredMemory. Keep actual captured embedding_enc, normally empty. |
| V2 | PushRequest | epoch items | Scoped array of Operation. |
| V2 | Receipt | op_id status stored_rev head_rev | Match ordered operation and disposition. Acknowledge delivery state by identity. Pull supplies authoritative base evidence. |
| V2 | PushReply | results | Array of Receipt. |
| V2 | Change | rev status op_id? blob | Server event with StoredMemory, retain evidence per inbox and head rules. |
| V2 | Page | epoch until cursor has_more changes total alive | Change array, finite page boundary, cursor and transient status counts. |

## Routes

| Method | Endpoint | Adapter | Request | Reply |
| --- | --- | --- | --- | --- |
| GET | /sync/capabilities | capabilities | none | Capabilities |
| POST | /push | put | PushReq | PushReply |
| POST | /push/batch | put_batch | items array of PushReq | BatchPushReply |
| GET | /pull | all | none, deletion filter local | PullReply |
| GET | /pull | fetch_rev | optional since | PullReply |
| GET | /max | max_updated_at | none | MaxReply |
| POST | /forget | forget | id only | BoolReply |
| GET | /count | count | none | CountReply |
| POST | /v2/push/batch | push_v2 | PushRequest | PushReply |
| GET | /v2/pull | pull_v2 | epoch after optional until | Page |
| GET | /v2/snapshot | pull_v2 | epoch after optional until | Page |
| POST | /v2/conflicts/resolve | resolve_conflicts | ResolveRequest | ResolveReply |
| GET | /v2/conflicts/resolutions | fetch_resolutions | epoch after optional until | ResolutionPage |

## Callers and failure paths

- commands/src/engine.rs build_transport selects RemoteTransport or LocalStore.
  build_remote and app/src/sync.rs build_remote_from_env resolve session before
  environment. Manual and auto sync, login publication, share import, typed RPC
  sync and runtime_http/v1/operations/sync.rs converge on the sync adapters.
  dispatch_sync_resolve.rs syncs before and after queue_conflict_resolution.
  User replacement content belongs to the sealed edit, never ResolutionDecision.
- app/src/sync.rs sync_controlled negotiates or uses cached V2 state. Capabilities
  404 allows legacy only before V2 binding. Never downgrade an established epoch.
  Both send helpers attach Authorization Bearer from RemoteConfig, never a body field.
  Route, lengths, identifiers, timing, deletion, ancestry and revisions are observable.
- Trace a dirty edit through storage/src/transport/local.rs and local/sync_schema.sql.
  One memory statement captures a sealed copy. local/sync.rs outgoing_through reads
  pending rows by sequence to a finite boundary, up to 100, serializes each operation
  for size with 256 bytes reserved and one byte per item against 1 MiB. Oversize
  fails locally. V1 clones blobs then constructs the items JSON. Only a batch 404
  invokes put_batch_fallback with ordered put calls. Check replacement count, map
  false to legacy_rejected and refetch after sending. Invalid legacy apply rolls
  back cursor and rows. Lost responses require LWW reconciliation.
- V2 serializes the scoped request again for transmission. No payload decrypt or
  reseal on either upload path. Match receipt count, op_id and status (applied,
  conflict_saved or legacy_rejected). Retain unresolved operations on ambiguous
  response. Pull pages before and after push. Snapshot and incremental checkpoints
  differ. Preserve decode failures with wire and reason, reject invalid page structure.
  Resolution pages bracket decision delivery when supported.
- commands/src/engine/parts/dispatch_sync_history.rs and dispatch_sync_restore.rs
  use commands/src/sync_flow.rs read_remote_sync_history via V2 pull. Missing local
  history requires matching epoch and selected remote event, cache_history and
  restore_sync_version. A restored edit enters ordinary pending capture and auto_sync.
  Conflict restore_op_id is a reference, never a second upload of plaintext.
- Audit error sinks separately. send can propagate response text, send_with_status
  prints up to 300 response characters and malformed batch diagnostics include text.
  send handles 401 via the local read-only gate. Keep server echoes, diagnostics,
  history, private logs and portable backups in later leak tests. No log or private
  projection belongs in a sync DTO.

Two acceptance gaps matter for reuse. #359 acknowledge writes legacy state for
both V1 outcomes and clears dirty by tuple equality. This cannot by itself prove
current-head identity after A → B → A. The fixed outgoing size estimate also
does not establish compliance with smaller advertised limits. Keep both cases
in the later identity and transport gates.

## Adjacent HTTP boundaries

The following counts cover direct send_json and zero-argument call sites in the
four source trees, including inline test code and excluding *_tests.rs files.
Each count measures sender sites in source.
Credential, provider and local API data stay under their own owners. No path here
authorizes adding a field to either sync protocol.

| File under Runtime crates | JSON sends | Calls without body | Owner and data lifetime |
| --- | --- | --- | --- |
| app/src/transport/remote.rs | 2 | 2 | Sync send and send_with_status above. |
| app/src/auth.rs | 1 | 1 | Session list /api/self/sessions and empty revoke request by ID, account lifetime. |
| app/src/auth/accounts.rs | 1 | 0 | Registration /register with user, pass_hash, salt and device_name, account setup. |
| app/src/auth/authorization.rs | 2 | 1 | Auth /auth/salt by user, /login with user, pass_hash and device_name, /login/totp with ticket, code and device_name during login. |
| app/src/auth/vault.rs | 1 | 2 | Vault /api/self/vault read and write kdf_salt, wrapped_urk, urk_nonce and version for key custody. /count checks remote occupancy. |
| app/src/login_transaction/account_receipts.rs | 1 | 0 | Account recovery conditional Vault publication through transaction resolution. |
| app/src/login_transaction/identity.rs | 2 | 2 | Session revoke by ID. Inline integration probe also exercises local /api/runtime/unlock, /api/health and /v1/host/transactions/logout. |
| app/src/login_transaction/keys.rs | 1 | 1 | Login reads and publishes Vault wrapping state. |
| app/src/login_transaction/login/publication.rs | 0 | 1 | Login verifies authentication salt by user. |
| app/src/login_transaction/prepared_login.rs | 2 | 3 | Login stages Vault and authentication updates, verifies remote salt before publication. |
| app/src/login_transaction/space.rs | 1 | 1 | Space admission reads /api/self and Vault, creates sessions with device_name and readonly, revokes by session ID. |
| app/src/review_approval.rs | 1 | 1 | Review /api/self/passkeys/review/events/{event_id}, consume with event_id and binding, revoke with event_id and reason. Preserve decision evidence. |
| app/src/embedding.rs | 1 | 0 | Configured embedding provider receives model and plaintext input array per inference, result feeds local vectors. |
| commands/src/classify.rs | 1 | 0 | Configured classification provider receives Core request body including prompt for one inference and bounded retries. |
| commands/src/net_rpc.rs | 1 | 1 | Local /api/health and /api/rpc carry v, id, operation_id, idempotency_key, scope, method, args and optional lifecycle for host request. |
| commands/src/engine/parts/run_tree_float.rs | 0 | 1 | Remote /health diagnostic, transient status. |
| commands/src/runtime_http/v1/operations/model_download.rs | 0 | 1 | Model installer retrieves artifact for local installation. |

ReviewBinding exposes owner, local_library_id, id, record_revision,
expected_memory_revision, claim_digest and intent_digest to the review authority.
Host hooks can observe post-remember, post-recall, post-forget and post-sync events.
Treat host, provider and explicit export output as separate disclosure boundaries.
app/src/share.rs encodes a user-directed plaintext gzip/base64 SharePayload
(v, kind, root_title, created_at, device, source_user, items). Each ShareItem
contains flattened metadata and unknown fields, supersedes, superseded_by,
see_also, id, parent_id, kind, tags, title, content, created_at, updated_at and
importance. The exported copy has its own recipient lifetime. Import remaps IDs.
Portable SQLite backup uses service/sharing_and_backup.rs sanitize_detached_backup
to remove grants and vacuum the detached copy.
