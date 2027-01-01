use super::{LocalStore, SessionKeys};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Deserialize, Serialize)]
struct Binding { addr: String, user: String, urk_fingerprint: String }

fn normalized_addr(addr: &str) -> String {
    let addr = addr.trim().trim_end_matches('/');
    let Some((scheme, rest)) = addr.split_once("://") else { return addr.to_owned(); };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(end);
    let (prefix, host) = authority.rsplit_once('@').map_or((String::new(), authority),
        |(credentials, host)| (format!("{credentials}@"), host));
    format!("{}://{prefix}{}{suffix}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase())
}

fn fingerprint(keys: &SessionKeys) -> Result<String> {
    ensure!(keys.has_vault(), "sync requires an authenticated account vault; register or log in first");
    Ok(hex::encode(Sha256::digest(crate::memory::crypto::derive_subkey(
        &keys.urk, b"rsrs:sync-binding:v1")?)))
}

pub(crate) fn write_sync_binding(store: &LocalStore, addr: &str, user: &str, keys: &SessionKeys) -> Result<()> {
    let binding = Binding { addr: normalized_addr(addr), user: user.to_owned(), urk_fingerprint: fingerprint(keys)? };
    store.meta_set("sync_binding_v1", &serde_json::to_string(&binding)?)
}

pub(super) fn ensure_sync_binding(store: &LocalStore, keys: &SessionKeys) -> Result<()> {
    let urk_fingerprint = fingerprint(keys)?;
    let path = store.database_path().context("sync binding requires a persistent library")?;
    let profile = crate::service::data_dir();
    let mut addr = String::new();
    let mut user = String::new();
    if profile.try_exists()? && path.parent().context("library has no parent")?.canonicalize()? == profile.canonicalize()? {
        #[derive(Deserialize)]
        struct Identity { #[serde(default)] addr: String, #[serde(default)] user: String }
        match std::fs::read(profile.join("session.json")) {
            Ok(bytes) => {
                let identity: Identity = serde_json::from_slice(&bytes)?;
                addr = normalized_addr(&identity.addr);
                user = identity.user;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let stored = store.meta_get("sync_binding_v1")?;
    if let Some(stored) = stored {
        let binding: Binding = serde_json::from_str(&stored)?;
        ensure!(binding.urk_fingerprint == urk_fingerprint, "sync vault does not match the local library binding");
        ensure!(binding.user.is_empty() || user.is_empty() || binding.user == user,
            "sync account does not match the local library binding");
        let bound_addr = normalized_addr(&binding.addr);
        ensure!(bound_addr.is_empty() || addr.is_empty() || bound_addr == addr,
            "sync server does not match the local library binding");
        if (binding.user.is_empty() && !user.is_empty()) || (bound_addr.is_empty() && !addr.is_empty()) {
            write_sync_binding(store, &addr, &user, keys)?;
        }
        return Ok(());
    }
    write_sync_binding(store, &addr, &user, keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MemoryTransport, protocol::Capabilities};
    use crate::memory::model::StoredMemory;
    use std::cell::Cell;

    #[derive(Default)]
    struct Remote { calls: Cell<usize>, pushes: Cell<usize> }
    impl MemoryTransport for Remote {
        fn capabilities(&self) -> Result<Option<Capabilities>> { self.calls.set(self.calls.get() + 1); Ok(None) }
        fn put(&self, _: &StoredMemory) -> Result<bool> { self.pushes.set(self.pushes.get() + 1); Ok(true) }
        fn all(&self, _: bool) -> Result<Vec<StoredMemory>> { Ok(vec![]) }
        fn max_updated_at(&self) -> Result<Option<String>> { Ok(None) }
        fn forget(&self, _: &str) -> Result<bool> { anyhow::bail!("unexpected forget") }
        fn count(&self) -> Result<i64> { Ok(0) }
    }
    fn session(addr: &str, user: &str) -> Result<()> {
        std::fs::write(crate::service::data_dir().join("session.json"),
            serde_json::to_vec(&serde_json::json!({"addr": addr, "user": user}))?)?;
        Ok(())
    }
    fn refused(store: &LocalStore, keys: &SessionKeys, reason: &str) {
        let remote = Remote::default();
        let error = crate::sync::sync_all(keys, store, &remote).expect_err("binding must reject sync");
        assert!(error.to_string().contains(reason), "{error}");
        assert_eq!((remote.calls.get(), remote.pushes.get()), (0, 0));
    }
    #[test]
    fn keyless_and_switched_account_server_or_urk_are_refused_before_push() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let store = LocalStore::open(&crate::service::data_dir().join("rsrs.db"))?;
        let keys = SessionKeys::from_urk([41; 32])?;
        write_sync_binding(&store, "https://example.test/Api", "alice", &keys)?;
        refused(&store, &SessionKeys::local_only(), "authenticated account vault");
        session("https://example.test/Api", "bob")?;
        refused(&store, &keys, "sync account");
        session("https://other.test/Api", "alice")?;
        refused(&store, &keys, "sync server");
        session("https://example.test/Api", "alice")?;
        refused(&store, &SessionKeys::from_urk([42; 32])?, "sync vault");
        Ok(())
    }
    #[test]
    fn upgraded_account_library_with_local_pending_rows_binds_and_syncs() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let store = LocalStore::open(&crate::service::data_dir().join("rsrs.db"))?;
        let keys = SessionKeys::from_urk([41; 32])?;
        session("https://example.test/Api", "asura")?;
        let embedder = crate::memory::search::HashingEmbedder::default();
        for user in ["asura", "local"] {
            let entry = serde_json::from_value(serde_json::json!({
                "id": user, "kind": "Context", "tags": [], "title": user,
                "content": "upgraded account content", "user": user, "computer": "test",
                "project": "test", "created_at": "2026-09-02T00:00:00Z",
                "updated_at": "2026-09-02T00:00:00Z", "emotion": -1.0, "parent_id": ""
            }))?;
            store.put(&crate::memory::MemoryEngine::seal(&keys, &embedder, &entry, user)?)?;
        }
        assert!(store.outgoing()?.iter().any(|op| op.blob.user == "local"));
        assert!(store.meta_get("sync_binding_v1")?.is_none());
        let remote = Remote::default();
        crate::sync::sync_all(&keys, &store, &remote)?;
        assert!(remote.pushes.get() >= 1);
        assert!(store.meta_get("sync_binding_v1")?.is_some());

        session("https://example.test/Api", "bob")?;
        refused(&store, &keys, "sync account");
        session("https://other.test/Api", "asura")?;
        refused(&store, &keys, "sync server");
        session("https://example.test/Api", "asura")?;
        refused(&store, &SessionKeys::from_urk([42; 32])?, "sync vault");
        Ok(())
    }
    #[test]
    fn explicit_binding_allows_matching_sync_and_ignores_another_profile() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let store = LocalStore::open(&crate::service::data_dir().join("rsrs.db"))?;
        let keys = SessionKeys::from_urk([41; 32])?;
        session("HTTPS://EXAMPLE.TEST/Api///", "alice")?;
        write_sync_binding(&store, "https://example.test/Api", "alice", &keys)?;
        let entry = serde_json::from_value(serde_json::json!({
            "id": "confirmed", "kind": "Context", "tags": [], "title": "Confirmed",
            "content": "confirmed local content", "user": "alice", "computer": "test",
            "project": "test", "created_at": "2026-09-02T00:00:00Z",
            "updated_at": "2026-09-02T00:00:00Z", "emotion": -1.0, "parent_id": ""
        }))?;
        store.put(&crate::memory::MemoryEngine::seal(&keys,
            &crate::memory::search::HashingEmbedder::default(), &entry, "alice")?)?;
        let remote = Remote::default();
        assert_eq!(crate::sync::sync_all(&keys, &store, &remote)?.pushed, 1);
        assert_eq!(remote.pushes.get(), 1);
        assert_eq!(remote.calls.get(), 1);
        let detached = tempfile::tempdir()?;
        let isolated = LocalStore::open(&detached.path().join("local.db"))?;
        write_sync_binding(&isolated, "https://other.test", "bob", &keys)?;
        crate::sync::sync_all(&keys, &isolated, &remote)?;
        Ok(())
    }
}
