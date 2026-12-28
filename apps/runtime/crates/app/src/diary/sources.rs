use super::*;
use std::collections::BTreeMap;

pub(super) const CHECKPOINT: &str = "diary_record_checkpoint_v1";

pub(super) struct Source {
    pub id: String,
    revision: String,
    legacy: Option<Box<StoredMemory>>,
}

impl Source {
    fn legacy(row: StoredMemory) -> Self {
        Self {
            id: row.id.clone(),
            revision: String::new(),
            legacy: Some(Box::new(row)),
        }
    }

    pub fn version(&self) -> String {
        match &self.legacy {
            Some(row) => version(row),
            None => self.revision.clone(),
        }
    }

    pub fn open(&self, store: &LocalStore, keys: Option<&SessionKeys>) -> Result<MemoryEntry> {
        self.read(store, |row| {
            MemoryEngine::open(keys.context("legacy diary keys required")?, row)
        })
    }

    pub fn read(
        &self,
        store: &LocalStore,
        legacy: impl FnOnce(&StoredMemory) -> Result<MemoryEntry>,
    ) -> Result<MemoryEntry> {
        if let Some(row) = &self.legacy {
            return legacy(row);
        }
        let entry = crate::service::local_memory::read(store, &self.id)?
            .filter(|entry| entry.importance == "trivial")
            .ok_or(FragmentSourceChanged)?;
        anyhow::ensure!(
            store.diary_revision(&self.id)?.map(record_version).as_ref() == Some(&self.revision),
            FragmentSourceChanged
        );
        Ok(entry)
    }
}

fn record_version(revision: i64) -> String {
    format!("record-v1:{revision}")
}

pub(super) fn exact(store: &LocalStore, id: &str) -> Result<Source> {
    if store.has_structured_records()? {
        let revision = store.diary_revision(id)?.ok_or(FragmentSourceChanged)?;
        return Ok(Source {
            id: id.to_owned(),
            revision: record_version(revision),
            legacy: None,
        });
    }
    store
        .active_memory_exact(id)?
        .filter(|row| row.local_importance == "trivial")
        .map(Source::legacy)
        .ok_or_else(|| FragmentSourceChanged.into())
}

// The cache can be replaced or partially committed independently of the library.
// Trust its metadata as a delta baseline only when the complete manifest matches.
fn fingerprint<'a>(rows: impl IntoIterator<Item = (&'a String, &'a String)>) -> String {
    let mut hash = Sha256::new();
    for (id, version) in rows {
        for value in [id, version] {
            hash.update((value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        }
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn diaries(store: &LocalStore, cache: Option<&Connection>) -> Result<Vec<Source>> {
    if !store.has_structured_records()? {
        return Ok(store
            .active_diary_entries(None, |_| String::new())?
            .into_iter()
            .map(Source::legacy)
            .collect());
    }
    let mut rows = BTreeMap::new();
    let mut since = None;
    if let Some(db) = cache {
        if let Some(value) = store.meta_get(CHECKPOINT)? {
            let (revision, expected): (i64, String) = serde_json::from_str(&value)?;
            let mut statement = db.prepare("SELECT id,source FROM diary_sources")?;
            let cached = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
            if (0..=store.retrieval_revision()?).contains(&revision)
                && fingerprint(&cached) == expected
            {
                since = Some(revision);
                rows = cached;
            }
        }
    }
    for (id, revision) in store.diary_revisions(since)? {
        if let Some(revision) = revision {
            rows.insert(id, record_version(revision));
        } else {
            rows.remove(&id);
        }
    }
    Ok(rows
        .into_iter()
        .map(|(id, revision)| Source {
            id,
            revision,
            legacy: None,
        })
        .collect())
}

pub(super) fn checkpoint(
    store: &LocalStore,
    sources: &[Source],
    revision: i64,
) -> Result<Option<String>> {
    if !store.has_structured_records()? {
        return Ok(None);
    }
    let rows = sources.iter().map(|source| (&source.id, &source.revision));
    let value = serde_json::to_string(&(revision, fingerprint(rows)))?;
    Ok((store.meta_get(CHECKPOINT)?.as_ref() != Some(&value)).then_some(value))
}
