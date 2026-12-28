//! Durable receipts live in the same SQLite transaction as their memory writes.
use super::{rest_dispatch::LibraryContext, transport, Problem, V1Result};
use axum::http::StatusCode;
use respire_app::metadata_gate::read_persisted_value;
use respire_app::transport::local::LocalStore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::runtime_http::v1) struct ExpectedScope {
    account_id: String,
    instance_id: String,
    generation: u64,
    data_dir: Option<String>,
    space_id: Option<String>,
}

impl ExpectedScope {
    pub(in crate::runtime_http::v1) fn check(
        &self,
        ctx: &LibraryContext<'_>,
        space: Option<&str>,
    ) -> V1Result<()> {
        let account = digest(ctx.scope.account.as_bytes());
        if self.account_id != account
            || self.instance_id != ctx.scope.instance.to_string()
            || self.generation != ctx.scope.generation
            || self
                .data_dir
                .as_ref()
                .is_some_and(|dir| std::path::Path::new(dir) != ctx.scope.canonical_profile)
            || self.space_id.as_deref().is_some_and(|id| Some(id) != space)
        {
            return Err(conflict(
                "scope_changed",
                "Expected scope does not match the serving library",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
pub(in crate::runtime_http::v1) struct Intent {
    pub operation_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub expected_scope: Option<ExpectedScope>,
}

pub(in crate::runtime_http::v1) struct WriteIntent {
    pub id: String,
    key: Option<String>,
    fingerprint: String,
    explicit_id: bool,
}

fn digest(value: &[u8]) -> String {
    hex::encode(Sha256::digest(value))
}

impl WriteIntent {
    pub(in crate::runtime_http::v1) fn new(
        intent: &Intent,
        method: &str,
        mut input: Value,
    ) -> V1Result<Self> {
        let id = intent
            .operation_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if id.trim().is_empty()
            || intent
                .idempotency_key
                .as_ref()
                .is_some_and(|key| key.trim().is_empty())
        {
            return Err(transport::invalid());
        }
        let object = input.as_object_mut().ok_or_else(transport::invalid)?;
        for key in [
            "operation_id",
            "idempotency_key",
            "expected_scope",
            "review_token",
        ] {
            object.remove(key);
        }
        Ok(Self {
            id,
            key: intent.idempotency_key.clone(),
            explicit_id: intent.operation_id.is_some(),
            fingerprint: digest(
                &serde_json::to_vec(&(method, input)).map_err(|_| transport::invalid())?,
            ),
        })
    }

    fn receipt_key(&self) -> String {
        receipt_key(&self.id)
    }

    pub(in crate::runtime_http::v1) fn replay(
        &self,
        store: &LocalStore,
    ) -> V1Result<Option<Value>> {
        let by_key = self
            .key
            .as_ref()
            .map(|key| {
                read_persisted_value(store, &format!("v1_memory_key_{}", digest(key.as_bytes())))
            })
            .transpose()
            .map_err(|_| transport::unavailable())?
            .flatten();
        let id = by_key.as_deref().unwrap_or(&self.id);
        let receipt = receipt(store, id)?;
        if by_key.is_some() && receipt.is_none() {
            return Err(transport::unavailable());
        }
        if let Some(value) = &receipt {
            if value["fingerprint"] != self.fingerprint
                || value["idempotency_key"] != json!(self.key)
                || (self.explicit_id && id != self.id)
            {
                return Err(conflict(
                    "idempotency_conflict",
                    "Write identity already belongs to a different request",
                ));
            }
        }
        Ok(receipt)
    }

    pub(in crate::runtime_http::v1) fn save(
        &self,
        store: &LocalStore,
        entry: &Value,
    ) -> anyhow::Result<Value> {
        let receipt = json!({"operation_id": self.id, "idempotency_key": self.key,
            "fingerprint": self.fingerprint, "outcome": "committed", "memory_id": entry["id"],
            "record_revision": entry["evidence"]["record_revision"], "committed_at": respire_app::review::now(),
            "item": entry});
        store.meta_set(&self.receipt_key(), &serde_json::to_string(&receipt)?)?;
        if let Some(key) = &self.key {
            store.meta_set(
                &format!("v1_memory_key_{}", digest(key.as_bytes())),
                &self.id,
            )?;
        }
        Ok(receipt)
    }
}

fn receipt_key(id: &str) -> String {
    format!("v1_memory_receipt_{}", digest(id.as_bytes()))
}

pub(in crate::runtime_http::v1) fn receipt(
    store: &LocalStore,
    id: &str,
) -> V1Result<Option<Value>> {
    read_persisted_value(store, &receipt_key(id))
        .map_err(|_| transport::unavailable())?
        .map(|value| serde_json::from_str(&value).map_err(|_| transport::unavailable()))
        .transpose()
}

/// Project the durable receipt onto the public OpenAPI MemoryWriteReceipt fields.
/// Replay still reads the complete persisted receipt, including its snapshot.
pub(in crate::runtime_http::v1) fn public_receipt(mut receipt: Value) -> V1Result<Value> {
    let object = receipt.as_object_mut().ok_or_else(transport::unavailable)?;
    object.retain(|key, _| {
        matches!(
            key.as_str(),
            "operation_id"
                | "idempotency_key"
                | "outcome"
                | "memory_id"
                | "record_revision"
                | "committed_at"
        )
    });
    Ok(receipt)
}

pub(in crate::runtime_http::v1) fn conflict(code: &'static str, title: &'static str) -> Problem {
    Problem::new(StatusCode::CONFLICT, code, title)
}

#[cfg(test)]
#[test]
fn keyless_receipt_and_review_track_committed_body() -> anyhow::Result<()> {
    use super::{memory_fields, memory_review_gate as gate, new_entry};
    use respire_app::service::local_memory;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memories.db");
    let store = LocalStore::open(&path)?;
    store.install_structured_source()?;
    let prefix = "x".repeat(500);
    let entry = new_entry("writer".into(), "title".into(), format!("{prefix}A"));
    let intent = Intent {
        operation_id: Some("one".into()),
        idempotency_key: Some("once".into()),
        expected_scope: None,
    };
    let item = memory_fields::item(&entry)?;
    assert_eq!(
        gate::entry_record_revision(&entry)?,
        item["evidence"]["record_revision"]
    );
    let request = WriteIntent::new(&intent, "create", item.clone())?;
    let revision = store.memory_revision()?;
    let commit = || {
        memory_fields::commit(&store, &entry, false, &[], &revision, || true)?;
        request.save(&store, &item)
    };
    let aborted: anyhow::Result<()> = store.write_transaction(|| {
        commit()?;
        anyhow::bail!("rollback after receipt")
    });
    assert!(aborted.is_err());
    assert!(request.replay(&store)?.is_none());
    assert!(store.read_record(&entry.id)?.is_none());
    store.write_transaction(commit)?;
    let saved = local_memory::read(&store, &entry.id)?.unwrap();
    let key = gate::library_key(&store, "writer")?;
    let token = gate::ReviewToken {
        v: 1,
        nonce: "session".into(),
        library_key: key.clone(),
        snapshot_generation: store.retrieval_revision()?,
        query_settings_hash: "settings".into(),
        model: "local".into(),
        content_hash: "query".into(),
        complete: true,
        candidates: vec![(entry.id.clone(), gate::memory_revision_token(&saved)?)],
    };
    let signed = gate::encode_review_token(&token)?;
    assert!(gate::verify_review_token(&store, &key, "query", &signed).is_err());
    gate::record_read_evidence(&token.nonce, &key, &entry.id, &token.candidates[0].1);
    gate::verify_review_token(&store, &key, "query", &signed)?;
    let mut changed = store.read_record(&entry.id)?.unwrap();
    changed.payload.content = format!("{prefix}B");
    store.put_record(&changed)?;
    assert!(gate::verify_review_token(&store, &key, "query", &signed).is_err());
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    let receipt = request.replay(&store)?.unwrap();
    assert_eq!(receipt["item"], item);
    assert!(public_receipt(receipt)?.get("item").is_none());
    let other = WriteIntent::new(&intent, "create", json!({"content":"other"}))?;
    assert!(other.replay(&store).is_err());
    Ok(())
}
