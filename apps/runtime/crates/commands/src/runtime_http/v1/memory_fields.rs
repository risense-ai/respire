//! Extended memory wire fields and relation validation.
use super::{
    super::{reads, rest_dispatch::LibraryContext, transport, V1Result},
    memory_intent::ExpectedScope,
};
use respire_app::{
    memory::{model::SourceRef, Kind},
    transport::{local::LocalStore, MemoryTransport},
    MemoryEntry, StoredMemory,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[path = "memory_relations.rs"]
pub(in crate::runtime_http::v1) mod relations;

#[derive(Default, Deserialize, Serialize)]
pub(in crate::runtime_http::v1) struct Fields {
    importance: Option<String>,
    project: Option<String>,
    memory_contract: Option<u8>,
    #[serde(default, deserialize_with = "nullable")]
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<Option<String>>,
    source_refs: Option<Vec<SourceRef>>,
    #[serde(default, deserialize_with = "nullable")]
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_until: Option<Option<String>>,
    supersedes: Option<String>,
    see_also: Option<Vec<String>>,
}

fn nullable<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

fn timestamp(value: Option<String>) -> V1Result<Option<String>> {
    value.as_deref().map(utc_timestamp).transpose()
}

pub(in crate::runtime_http::v1) fn utc_timestamp(value: &str) -> V1Result<String> {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|time| {
            time.to_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .map_err(|_| transport::invalid())
}

impl Fields {
    pub(in crate::runtime_http::v1) fn is_empty(&self) -> bool {
        self.importance.is_none()
            && self.project.is_none()
            && self.memory_contract.is_none()
            && self.summary.is_none()
            && self.source_refs.is_none()
            && self.valid_until.is_none()
            && self.supersedes.is_none()
            && self.see_also.is_none()
    }

    pub(in crate::runtime_http::v1) fn inherit(
        &self,
        entry: &mut MemoryEntry,
        sources: &[MemoryEntry],
    ) -> V1Result<()> {
        let first = sources.first().ok_or_else(transport::invalid)?;
        if self.importance.is_none() {
            if sources.iter().any(|old| old.importance != first.importance) {
                return Err(transport::invalid());
            }
            entry.importance = first.importance.clone();
        }
        if self.project.is_none() {
            if sources.iter().any(|old| old.project != first.project) {
                return Err(transport::invalid());
            }
            entry.project = first.project.clone();
        }
        Ok(())
    }

    pub(in crate::runtime_http::v1) fn metadata_patch(
        &self,
    ) -> V1Result<Option<respire_app::service::MetadataPatch>> {
        let valid_until = self.valid_until.clone().map(timestamp).transpose()?;
        Ok(
            (self.summary.is_some() || self.source_refs.is_some() || self.valid_until.is_some())
                .then(|| respire_app::service::MetadataPatch {
                    summary: self.summary.clone(),
                    source_refs: self.source_refs.clone(),
                    valid_until,
                    ..Default::default()
                }),
        )
    }

    pub(in crate::runtime_http::v1) fn apply(self, entry: &mut MemoryEntry) -> V1Result<()> {
        if let Some(importance) = self.importance {
            if !matches!(importance.as_str(), "important" | "trivial") {
                return Err(transport::invalid());
            }
            entry.importance = importance;
        }
        if let Some(project) = self.project {
            entry.project = project;
        }
        if let Some(supersedes) = self.supersedes {
            entry.supersedes = supersedes;
        }
        if let Some(see_also) = self.see_also {
            entry.see_also = see_also
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
        }
        let extended = self.summary.is_some()
            || self.source_refs.is_some()
            || self.valid_until.is_some()
            || matches!(
                entry.kind,
                Kind::SelfNote | Kind::Hypothesis | Kind::Reflection
            );
        if let Some(contract) = self.memory_contract {
            if contract != 1 && (contract != 0 || extended || entry.metadata.memory_contract != 0) {
                return Err(transport::invalid());
            }
            entry.metadata.memory_contract = contract;
        } else if extended {
            entry.metadata.memory_contract = 1;
        }
        if let Some(summary) = self.summary {
            entry.metadata.summary = summary;
        }
        if let Some(refs) = self.source_refs {
            entry.metadata.source_refs = refs;
        }
        if let Some(until) = self.valid_until {
            entry.metadata.valid_until = timestamp(until)?;
        }
        entry
            .metadata
            .validate()
            .map_err(|_| transport::invalid())?;
        Ok(())
    }
}

pub(in crate::runtime_http::v1) fn check_scope(
    ctx: &LibraryContext<'_>,
    space: Option<String>,
    expected: Option<&ExpectedScope>,
) -> V1Result<()> {
    if let Some(expected) = expected {
        let selected = reads::resolve_memory_space(ctx, space)?.unwrap_or(reads::space_id(ctx)?);
        expected.check(ctx, Some(&selected))?;
    }
    Ok(())
}

pub(in crate::runtime_http::v1) fn validate_links(
    ctx: &LibraryContext<'_>,
    store: &LocalStore,
    entry: &MemoryEntry,
) -> V1Result<()> {
    for id in std::iter::once(&entry.parent_id)
        .chain(std::iter::once(&entry.supersedes))
        .chain(&entry.see_also)
    {
        if id.is_empty() {
            continue;
        }
        if *id == entry.id {
            return Err(transport::invalid());
        }
        if store
            .active_memory_exact(id)
            .map_err(super::write_failure)?
            .is_none()
        {
            return Err(super::missing_memory());
        }
    }
    for (start, parent) in [(&entry.parent_id, true), (&entry.supersedes, false)] {
        let mut cursor = start.clone();
        let mut visited = std::collections::HashSet::new();
        while !cursor.is_empty() {
            if cursor == entry.id || !visited.insert(cursor.clone()) {
                return Err(transport::invalid());
            }
            let current = ctx
                .library
                .memory_exact(store, &cursor)
                .map_err(super::write_failure)?
                .ok_or_else(super::missing_memory)?;
            cursor = if parent {
                current.parent_id
            } else {
                current.supersedes
            };
        }
    }
    Ok(())
}

pub(in crate::runtime_http::v1) fn item(entry: &MemoryEntry) -> V1Result<Value> {
    let validated: Value =
        respire_app::core_sdk::execute("memory_metadata_validate", json!({"entry": entry}))
            .map_err(super::write_failure)?;
    let revision = match validated.get("record_revision") {
        Some(Value::String(revision)) => Some(revision.as_str()),
        None | Some(Value::Null) if entry.metadata.memory_contract == 0 => None,
        _ => return Err(transport::unavailable()),
    };
    Ok(item_with_revision(entry, revision))
}

pub(super) fn item_with_revision(entry: &MemoryEntry, revision: Option<&str>) -> Value {
    let mut value = reads::item(entry.clone());
    if let Some(revision) = revision {
        value["evidence"] = json!({"record_revision": revision});
    }
    value
}

/// Called inside the receipt's transaction; checked storage writes start their own
/// transaction and therefore cannot be nested in this publication.
pub(in crate::runtime_http::v1) fn commit(
    keys: &respire_app::SessionKeys,
    store: &LocalStore,
    entry: &MemoryEntry,
    previous: Option<&str>,
    admit: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    let current = store.active_memory_exact(&entry.id)?;
    anyhow::ensure!(
        match (previous, current.as_ref()) {
            (None, None) => true,
            (Some(expected), Some(row)) => row.source_token() == expected,
            _ => false,
        },
        respire_app::transport::local::MemorySourceChanged
    );
    respire_app::metadata_gate::ensure_write(store, entry)?;
    respire_app::metadata_gate::ensure_sources(keys, store, entry)?;
    let old = current
        .as_ref()
        .map(|row| respire_app::MemoryEngine::open(keys, row))
        .transpose()?;
    relations::update(keys, store, entry, old.as_ref())?;
    let owner = current
        .as_ref()
        .map(|row| row.user.as_str())
        .unwrap_or(&entry.user);
    let sealed = respire_app::MemoryEngine::seal_for_indexing(keys, entry, owner)?;
    anyhow::ensure!(admit(), "memory commit was not admitted");
    anyhow::ensure!(
        store.put_inner(&sealed, true)?,
        "memory write was not committed"
    );
    Ok(())
}

/// Single-transaction diary commit; validates every merged duplicate inside the caller's transaction.
pub(in crate::runtime_http::v1) fn commit_diary(
    keys: &respire_app::SessionKeys,
    store: &LocalStore,
    entry: &MemoryEntry,
    previous: Option<&str>,
    duplicates: &[StoredMemory],
    admit: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    for duplicate in duplicates {
        let current = store.active_memory_exact(&duplicate.id)?;
        let matches = current
            .as_ref()
            .is_some_and(|row| row.source_token() == duplicate.source_token());
        anyhow::ensure!(matches, respire_app::transport::local::MemorySourceChanged);
    }
    commit(keys, store, entry, previous, admit)?;
    for duplicate in duplicates {
        store.forget(&duplicate.id)?;
    }
    Ok(())
}
