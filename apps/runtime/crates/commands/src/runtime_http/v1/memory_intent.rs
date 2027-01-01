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
        for key in ["operation_id", "idempotency_key", "expected_scope", "review_token"] {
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
        let id = entry["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing memory ID"))?;
        let snapshot = store
            .active_memory_exact(id)?
            .ok_or_else(|| anyhow::anyhow!("committed memory missing"))?;
        let receipt = json!({"operation_id": self.id, "idempotency_key": self.key,
            "fingerprint": self.fingerprint, "outcome": "committed", "memory_id": entry["id"],
            "record_revision": entry["evidence"]["record_revision"], "committed_at": respire_app::review::now(),
            "parent_id":snapshot.local_parent_id, "snapshot": snapshot, "item": entry});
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
            "operation_id" | "idempotency_key" | "outcome" | "memory_id"
                | "record_revision" | "committed_at"
        )
    });
    Ok(receipt)
}

pub(in crate::runtime_http::v1) fn conflict(code: &'static str, title: &'static str) -> Problem {
    Problem::new(StatusCode::CONFLICT, code, title)
}
