//! Exact-revision review tokens and full-body read evidence for dedup-gated writes.
use super::super::{transport, Problem, V1Result};
use axum::http::StatusCode;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use respire_app::{transport::local::LocalStore, StoredMemory};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

static READ_EVIDENCE: OnceLock<Mutex<HashSet<(String, String, String, String)>>> = OnceLock::new();

fn evidence_store() -> &'static Mutex<HashSet<(String, String, String, String)>> {
    READ_EVIDENCE.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(super) fn signing_hmac_key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut key = [0u8; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key
    })
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(super) fn hmac_sha256(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..key.len() {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    outer.finalize().into()
}

pub(super) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(in crate::runtime_http::v1) fn memory_revision_token(row: &StoredMemory) -> String {
    sha256_hex(row.ciphertext.as_bytes())
}

pub(in crate::runtime_http::v1) fn entry_record_revision(
    entry: &respire_app::MemoryEntry,
    row: &StoredMemory,
) -> String {
    super::memory_fields::item(entry)
        .ok()
        .and_then(|item| {
            item.get("evidence")
                .and_then(|ev| ev.get("record_revision"))
                .and_then(|rev| rev.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| memory_revision_token(row))
}

pub(in crate::runtime_http::v1) fn library_key(
    store: &LocalStore,
    account: &str,
) -> anyhow::Result<String> {
    let identity = store.library_identity()?;
    Ok(sha256_hex(format!("{account}:{identity}").as_bytes()))
}

pub(in crate::runtime_http::v1) fn record_read_evidence(
    review_session: &str,
    lib_key: &str,
    memory_id: &str,
    revision: &str,
) {
    let session = review_session.trim();
    if session.is_empty() {
        return;
    }
    let mut guard = evidence_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert((
        session.to_owned(),
        lib_key.to_owned(),
        memory_id.to_owned(),
        revision.to_owned(),
    ));
}

pub(crate) fn record_show_read_evidence(
    store: &LocalStore,
    account: &str,
    row: &StoredMemory,
    review_session: Option<&str>,
) {
    let Some(session) = review_session.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let rev = memory_revision_token(row);
    if let Ok(lib_key) = library_key(store, account) {
        record_read_evidence(session, &lib_key, &row.id, &rev);
    }
}

pub(in crate::runtime_http::v1) fn has_read_evidence(
    review_session: &str,
    lib_key: &str,
    memory_id: &str,
    revision: &str,
) -> bool {
    let session = review_session.trim();
    if session.is_empty() {
        return false;
    }
    let guard = evidence_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.contains(&(
        session.to_owned(),
        lib_key.to_owned(),
        memory_id.to_owned(),
        revision.to_owned(),
    ))
}

pub(super) struct SnapshotTuple {
    pub retrieval_revision: i64,
    pub query_settings_hash: String,
    pub model: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct ReviewToken {
    pub v: u8,
    pub nonce: String,
    pub library_key: String,
    pub snapshot_generation: i64,
    pub query_settings_hash: String,
    pub model: String,
    pub content_hash: String,
    pub candidates: Vec<(String, String)>,
    pub complete: bool,
}

pub(super) fn encode_review_token(token: &ReviewToken) -> V1Result<String> {
    let raw = serde_json::to_vec(token).map_err(|_| transport::unavailable())?;
    let payload = URL_SAFE_NO_PAD.encode(raw);
    let mac = hmac_sha256(signing_hmac_key(), payload.as_bytes());
    Ok(format!("{payload}.{}", URL_SAFE_NO_PAD.encode(mac)))
}

pub(super) fn decode_review_token(raw: &str) -> V1Result<ReviewToken> {
    let (payload, sig_b64) = raw.split_once('.').ok_or_else(transport::invalid)?;
    if payload.is_empty() || sig_b64.is_empty() || sig_b64.contains('.') {
        return Err(transport::invalid());
    }
    let provided_mac = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| transport::invalid())?;
    let expected_mac = hmac_sha256(signing_hmac_key(), payload.as_bytes());
    if !ct_eq(&provided_mac, &expected_mac) {
        return Err(transport::invalid());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| transport::invalid())?;
    let token: ReviewToken = serde_json::from_slice(&bytes).map_err(|_| transport::invalid())?;
    if token.v != 1 || token.library_key.is_empty() || token.content_hash.is_empty() {
        return Err(transport::invalid());
    }
    Ok(token)
}

pub(super) fn verify_review_token(
    store: &LocalStore,
    lib_key: &str,
    content_hash: &str,
    raw_token: &str,
) -> V1Result<SnapshotTuple> {
    let token = decode_review_token(raw_token)?;
    if token.library_key != lib_key
        || token.content_hash != content_hash
        || token.nonce.trim().is_empty()
    {
        return Err(transport::invalid());
    }
    if !token.complete {
        return Err(Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "candidate_review_required",
            "Incomplete candidate set cannot satisfy review; paginate or increase limit.",
        ));
    }
    for (id, expected_rev) in &token.candidates {
        if !has_read_evidence(&token.nonce, lib_key, id, expected_rev) {
            return Err(Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "candidate_review_required",
                "Qualifying candidates must be read via GET /v1/memories/{id} with review_session before creating a new important memory.",
            ));
        }
        let current = store
            .active_memory_exact(id)
            .map_err(super::write_failure)?;
        let matches = current
            .as_ref()
            .is_some_and(|row| memory_revision_token(row) == *expected_rev);
        if !matches {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "candidate_set_stale",
                "Reviewed candidate changed or was deleted since review; restart candidate lookup.",
            ));
        }
    }
    Ok(SnapshotTuple {
        retrieval_revision: token.snapshot_generation,
        query_settings_hash: token.query_settings_hash,
        model: token.model,
    })
}

fn has_active_important_memory(store: &LocalStore) -> anyhow::Result<bool> {
    use respire_app::transport::MemoryTransport;
    Ok(store
        .all(false)?
        .into_iter()
        .any(|row| !row.deleted && row.local_importance == "important"))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn enforce_create_dedup_gate(
    store: &LocalStore,
    keys: &respire_app::SessionKeys,
    account: &str,
    entry: &respire_app::MemoryEntry,
    has_metadata_patch: bool,
    review_token: Option<&str>,
    allow_root: Option<bool>,
) -> V1Result<Option<SnapshotTuple>> {
    let extended_kind = matches!(
        entry.kind,
        respire_app::memory::Kind::Hypothesis
            | respire_app::memory::Kind::Reflection
            | respire_app::memory::Kind::SelfNote
    );
    let ordinary_trivial =
        entry.importance == "trivial" && !has_metadata_patch && !extended_kind;
    if ordinary_trivial {
        return Ok(None);
    }
    let snapshot_tuple = if !entry.supersedes.is_empty() || !entry.see_also.is_empty() {
        None
    } else if let Some(token) = review_token {
        let lib_key = library_key(store, account).map_err(super::write_failure)?;
        let content_hash = sha256_hex(entry.content.as_bytes());
        Some(verify_review_token(store, &lib_key, &content_hash, token)?)
    } else {
        let page = super::memory_business::classify_candidates_snapshot(
            store,
            keys,
            account,
            &entry.content,
            respire_app::service::DEFAULT_CANDIDATE_LIMIT,
            None,
        )?;
        if !page.merge.is_empty() || page.truncated || !page.parent.is_empty() {
            let mut extensions = serde_json::Map::new();
            extensions.insert(
                "candidates".to_owned(),
                serde_json::json!({ "merge": page.merge, "parent": page.parent }),
            );
            extensions.insert(
                "retrieval_revision".to_owned(),
                serde_json::json!(page.retrieval_revision),
            );
            extensions.insert("limit".to_owned(), serde_json::json!(page.limit));
            extensions.insert("truncated".to_owned(), serde_json::json!(page.truncated));
            extensions.insert(
                "total_candidates".to_owned(),
                serde_json::json!(page.total_candidates),
            );
            extensions.insert("next_cursor".to_owned(), serde_json::json!(page.next_cursor));
            extensions.insert("review_token".to_owned(), serde_json::json!(page.review_token));
            extensions.insert("review_session".to_owned(), serde_json::json!(page.review_session));
            return Err(Problem::with_extensions(
                StatusCode::UNPROCESSABLE_ENTITY,
                "https://respire.dev/problems/candidate-review-required",
                "candidate_review_required",
                "Candidate review required",
                "Qualifying merge or parent candidates must be read before creating a new important memory.",
                extensions,
            ));
        }
        Some(SnapshotTuple {
            retrieval_revision: page.retrieval_revision,
            query_settings_hash: page.query_settings_hash,
            model: page.model,
        })
    };
    if entry.parent_id.trim().is_empty()
        && allow_root != Some(true)
        && has_active_important_memory(store).map_err(super::write_failure)?
    {
        return Err(Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parent_required",
            "New governed memories in a non-empty library require parent_id or allow_root: true.",
        ));
    }
    Ok(snapshot_tuple)
}
