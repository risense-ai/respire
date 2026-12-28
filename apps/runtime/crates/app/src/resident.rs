//! Host-side authorized catalog cache; private retrieval state stays in Core.
use anyhow::Result;
use respire_protocol::StoredMemory;
use respire_storage::transport::local::LocalStore;
use crate::review::AuthorizedRecallSource;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

struct Cache {
    identity: Vec<u8>,
    revision: i64,
    memories: Arc<Vec<StoredMemory>>,
    lease: Arc<respire_core_sdk::ResidentLease>,
    pending: usize,
}

#[cfg(test)]
#[path = "resident_tests.rs"]
mod tests;

static CACHE: Mutex<Option<Arc<Cache>>> = Mutex::new(None);
static AUTHORIZED_CACHE: Mutex<Option<Arc<AuthorizedRecallSource>>> = Mutex::new(None);
static REFRESH: Mutex<()> = Mutex::new(());
static EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn clear() -> Result<()> {
    let mut slot = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?;
    let mut authorized = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?;
    EPOCH.fetch_add(1, Ordering::AcqRel);
    let retired = (slot.take(), authorized.take());
    drop(authorized);
    drop(slot);
    drop(retired);
    Ok(())
}

pub(crate) fn authorized_source(store: &LocalStore, owner: &str) -> Result<Arc<AuthorizedRecallSource>> {
    let epoch = EPOCH.load(Ordering::Acquire);
    let model = store.retrieval_model()?;
    let generation = store.active_generation_key()?;
    let identity = serde_json::to_vec(&(
        store.library_identity()?, store.resident_library_id()?, &generation, owner, &model,
    ))?;
    let cached_source = || -> Result<_> {
        let slot = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?;
        Ok(slot.as_ref().filter(|source| source.identity == identity && source.lease.current()).cloned())
    };
    let heat = crate::read_heat::effective()?.unwrap_or(false);
    if !heat {
        if let Some(source) = cached_source()? {
            if source.revision == store.retrieval_revision()? && source.memory_revision() == store.memory_revision()? {
                return Ok(source);
            }
        }
    }
    // Only refreshes serialize. Recheck after waiting for another publisher.
    let _refresh = REFRESH.lock().map_err(|_| anyhow::anyhow!("resident refresh poisoned"))?;
    let base = cached_source()?;
    let delta = store.authorized_recall_delta(owner, &generation, base.as_ref().map(|s| s.revision),
        base.as_ref().filter(|_| heat).map(|s| &s.heat))?;
    if let Some(source) = &base {
        if delta.revision == source.revision && delta.memory_revision == source.memory_revision()
            && delta.rows.is_empty() && delta.removed.is_empty() {
            return Ok(Arc::clone(source));
        }
    }
    let source = Arc::new(AuthorizedRecallSource::refresh(identity, &model, base.as_deref(), delta)?);
    if store.retrieval_revision()? == source.revision && store.memory_revision()? == source.memory_revision()
        && store.active_generation_key()? == generation && store.retrieval_model()? == model {
        let mut slot = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?;
        if EPOCH.load(Ordering::Acquire) == epoch && source.lease.current() {
            let retired = slot.replace(Arc::clone(&source));
            drop(slot);
            drop(retired);
        }
    }
    Ok(source)
}

pub fn recall_catalog(store: &LocalStore)
    -> Result<(Arc<Vec<StoredMemory>>, usize, Arc<respire_core_sdk::ResidentLease>)> {
    let epoch = EPOCH.load(Ordering::Acquire);
    let generation = store.active_generation_key()?;
    let model = store.retrieval_model()?;
    let identity = serde_json::to_vec(&(store.library_identity()?, store.resident_library_id()?, &generation, &model))?;
    let revision = store.retrieval_revision()?;
    let cached = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?.clone();
    if let Some(cache) = cached.as_ref().filter(|cache| cache.lease.current() && cache.identity == identity && cache.revision == revision) {
        return Ok((Arc::clone(&cache.memories), cache.pending, Arc::clone(&cache.lease)));
    }
    // Serialize refreshes, keeping SQLite reads and Core publication outside the reader lock.
    let _refresh = REFRESH.lock().map_err(|_| anyhow::anyhow!("resident refresh poisoned"))?;
    let cached = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?.clone();
    let revision = store.retrieval_revision()?;
    let matching = cached.as_ref().filter(|cache| cache.lease.current() && cache.identity == identity);
    if let Some(cache) = matching.filter(|cache| cache.revision == revision) {
        return Ok((Arc::clone(&cache.memories), cache.pending, Arc::clone(&cache.lease)));
    }
    let matching = matching.filter(|cache| cache.revision <= revision);
    let (revision, rows, removed) = store.resident_delta(matching.map(|cache| cache.revision), &generation)?;
    let mut snapshots = Vec::with_capacity(rows.len());
    let mut delta = Vec::with_capacity(rows.len());
    for (memory, entry) in rows {
        snapshots.push(respire_core_sdk::Snapshot::new(&memory, Some(entry)));
        delta.push(memory);
    }
    let lease = respire_core_sdk::ResidentLease::publish(uuid::Uuid::new_v4().to_string(),
        matching.map(|cache| cache.lease.as_ref()), &model, &snapshots, &removed)?;
    drop(snapshots);
    let changed: HashSet<&str> = delta.iter().map(|memory| memory.id.as_str()).collect();
    let removed: HashSet<&str> = removed.iter().map(String::as_str).collect();
    let mut memories = Vec::new();
    if let Some(cache) = matching {
        memories.extend(cache.memories.iter().filter(|memory|
            !changed.contains(memory.id.as_str()) && !removed.contains(memory.id.as_str())).cloned());
    }
    memories.extend(delta);
    let pending = memories.iter().filter(|memory| memory.local_artifact.is_empty()).count();
    let memories = Arc::new(memories);
    anyhow::ensure!(lease.current() && store.active_generation_key()? == generation
        && store.retrieval_revision()? == revision, "resident source changed during publication");
    let mut slot = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?;
    anyhow::ensure!(EPOCH.load(Ordering::Acquire) == epoch, "library changed during resident refresh");
    *slot = Some(Arc::new(Cache { identity, revision, memories:Arc::clone(&memories), lease:Arc::clone(&lease), pending }));
    Ok((memories, pending, lease))
}
