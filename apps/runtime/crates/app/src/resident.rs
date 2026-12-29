//! Host-side authorized catalog cache; private retrieval state stays in Core.
use anyhow::Result;
use respire_protocol::StoredMemory;
use respire_storage::transport::local::LocalStore;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

struct Cache {
    identity: Vec<u8>,
    revision: i64,
    memories: Arc<Vec<StoredMemory>>,
    lease: Arc<respire_core_sdk::ResidentLease>,
    pending: HashSet<String>,
}

struct AuthorizedCache {
    identity: Vec<u8>,
    snapshot: Vec<u8>,
    ids: HashSet<String>,
    lease: Arc<respire_core_sdk::ResidentLease>,
}

#[cfg(test)]
#[path = "resident_tests.rs"]
mod tests;

static CACHE: Mutex<Option<Arc<Cache>>> = Mutex::new(None);
static AUTHORIZED_CACHE: Mutex<Option<Arc<AuthorizedCache>>> = Mutex::new(None);
static REFRESH: Mutex<()> = Mutex::new(());
static EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn clear() -> Result<()> {
    let mut slot = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?;
    let mut authorized = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?;
    EPOCH.fetch_add(1, Ordering::AcqRel);
    *slot = None;
    *authorized = None;
    Ok(())
}

/// Retain only a Core lease; every request still obtains its own authorized source and proofs.
pub fn recall_authorized_lease(store: &LocalStore, owner: &str,
    source: &crate::review::AuthorizedRecallSource) -> Result<Arc<respire_core_sdk::ResidentLease>> {
    let epoch = EPOCH.load(Ordering::Acquire);
    let model = store.retrieval_model()?;
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(store.library_identity()?, store.active_generation_key()?, owner, &model))?);
    let identity = hash.finalize().to_vec();
    // Include the complete authorized snapshot, including artifacts and heat. Content
    // revision alone deliberately excludes those fields and cannot identify a Core view.
    let snapshot = Sha256::digest(serde_json::to_vec(source.snapshots())?).to_vec();
    let _refresh = REFRESH.lock().map_err(|_| anyhow::anyhow!("resident refresh poisoned"))?;
    let cached = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?.clone();
    let matching = cached.as_ref().filter(|cached| cached.identity == identity && cached.lease.current());
    if let Some(cached) = matching.filter(|cached| cached.snapshot == snapshot) {
        return Ok(Arc::clone(&cached.lease));
    }
    let source_current = store.memory_revision()? == source.memory_revision();
    let ids: HashSet<String> = source.memories().iter().map(|memory| memory.id.clone()).collect();
    let removed: Vec<String> = matching.map(|cached| cached.ids.difference(&ids).cloned().collect()).unwrap_or_default();
    let lease = respire_core_sdk::ResidentLease::publish(uuid::Uuid::new_v4().to_string(),
        matching.map(|cached| cached.lease.as_ref()), &model, source.snapshots(), &removed)?;
    let mut slot = AUTHORIZED_CACHE.lock().map_err(|_| anyhow::anyhow!("authorized resident cache poisoned"))?;
    // A cleared context cannot be repopulated by an earlier in-flight publication.
    if source_current && store.memory_revision()? == source.memory_revision()
        && EPOCH.load(Ordering::Acquire) == epoch && lease.current() {
        *slot = Some(Arc::new(AuthorizedCache { identity, snapshot, ids, lease: Arc::clone(&lease) }));
    }
    Ok(lease)
}

pub fn recall_catalog(store: &LocalStore, model: &str, indexed_only: bool)
    -> Result<(Arc<Vec<StoredMemory>>, usize, Arc<respire_core_sdk::ResidentLease>)> {
    let mut hash = Sha256::new();
    hash.update(store.library_identity()?.as_bytes());
    hash.update(store.active_generation_key()?.as_bytes());
    hash.update(model.as_bytes());
    hash.update([u8::from(indexed_only)]);
    let identity = hash.finalize().to_vec();
    let revision = store.retrieval_revision()?;
    let cached = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?.clone();
    if let Some(cache) = cached.as_ref().filter(|cache| cache.lease.current() && cache.identity == identity && cache.revision == revision) {
        return Ok((Arc::clone(&cache.memories), cache.pending.len(), Arc::clone(&cache.lease)));
    }
    // Serialize refreshes, keeping source reads and Core publication outside the reader lock.
    let _refresh = REFRESH.lock().map_err(|_| anyhow::anyhow!("resident refresh poisoned"))?;
    let epoch = EPOCH.load(Ordering::Acquire);
    let cached = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?.clone();
    let revision = store.retrieval_revision()?;
    let matching = cached.as_ref().filter(|cache| cache.lease.current() && cache.identity == identity);
    if let Some(cache) = matching.filter(|cache| cache.revision == revision) {
        return Ok((Arc::clone(&cache.memories), cache.pending.len(), Arc::clone(&cache.lease)));
    }
    let matching = matching.filter(|cache| cache.revision <= revision);
    let (revision, records, mut removed) = store.retrieval_delta(matching.map(|cache| cache.revision))?;
    let changed: HashSet<_> = records.iter().map(|record| record.entry.id.clone()).collect();
    let mut pending = matching.map(|cache| cache.pending.clone()).unwrap_or_default();
    for id in &removed { pending.remove(id); }
    let mut delta = Vec::with_capacity(records.len());
    let mut snapshots = Vec::with_capacity(records.len());
    for record in records {
        if record.memory.local_artifact.is_empty() {
            pending.insert(record.entry.id.clone());
            if indexed_only {
                // A ready source may become pending; retire its old base-view body too.
                removed.push(record.entry.id);
                continue;
            }
        } else { pending.remove(&record.entry.id); }
        snapshots.push(respire_core_sdk::Snapshot::new(&record.memory, Some(record.entry)));
        delta.push(record.memory);
    }
    let lease = respire_core_sdk::ResidentLease::publish(uuid::Uuid::new_v4().to_string(),
        matching.map(|cache| cache.lease.as_ref()), model, &snapshots, &removed)?;
    drop(snapshots);
    let removed: HashSet<&str> = removed.iter().map(String::as_str).collect();
    let mut memories = Vec::new();
    if let Some(cache) = matching {
        memories.extend(cache.memories.iter().filter(|memory|
            !changed.contains(&memory.id) && !removed.contains(memory.id.as_str())).cloned());
    }
    memories.extend(delta);
    let pending_count = pending.len();
    let memories = Arc::new(memories);
    let mut slot = CACHE.lock().map_err(|_| anyhow::anyhow!("resident catalog cache poisoned"))?;
    anyhow::ensure!(EPOCH.load(Ordering::Acquire) == epoch, "library changed during resident refresh");
    *slot = Some(Arc::new(Cache { identity, revision, memories:Arc::clone(&memories), lease:Arc::clone(&lease), pending }));
    Ok((memories, pending_count, lease))
}
