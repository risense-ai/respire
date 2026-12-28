use super::*;
use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi, CredentialPersistence};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Slot = (Option<String>, String, String);
type MemorySlots = Arc<Mutex<HashMap<Slot, Arc<keyring::mock::MockCredential>>>>;
#[derive(Default)]
struct MemoryKeyring(MemorySlots);
struct SharedCredential(Arc<keyring::mock::MockCredential>);
impl CredentialApi for SharedCredential {
    fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
        self.0.set_secret(secret)
    }
    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        self.0.get_secret()
    }
    fn delete_credential(&self) -> keyring::Result<()> {
        self.0.delete_credential()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
impl CredentialBuilderApi for MemoryKeyring {
    fn build(
        &self,
        target: Option<&str>,
        service: &str,
        user: &str,
    ) -> keyring::Result<Box<Credential>> {
        let slot = (
            target.map(str::to_owned),
            service.to_owned(),
            user.to_owned(),
        );
        let credential = self
            .0
            .lock()
            .map_err(|_| {
                keyring::Error::PlatformFailure(Box::new(std::io::Error::other(
                    "keygen handoff test credential store lock was poisoned",
                )))
            })?
            .entry(slot)
            .or_default()
            .clone();
        Ok(Box::new(SharedCredential(credential)))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn persistence(&self) -> CredentialPersistence {
        CredentialPersistence::ProcessOnly
    }
}
pub(super) struct RestoreMock(MemorySlots);
impl Drop for RestoreMock {
    fn drop(&mut self) {
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    }
}

pub(super) fn memory_keyring() -> RestoreMock {
    let store = MemorySlots::default();
    keyring::set_default_credential_builder(Box::new(MemoryKeyring(store.clone())));
    RestoreMock(store)
}

pub(super) fn host_material() -> Result<respire_protocol::HostAuthKeygenMaterial> {
    let (super_password, _, kdf_salt, wrapped_urk, urk_nonce) = crate::auth::new_vault_v4()?;
    let keyring_account = format!("login-{}", uuid::Uuid::new_v4().simple());
    let keyring_backend = crate::keystore::import_credential(&keyring_account, "super", &super_password)?;
    Ok(respire_protocol::HostAuthKeygenMaterial { super_password, kdf_salt, wrapped_urk,
        urk_nonce, keyring_account, keyring_backend: keyring_backend.to_owned() })
}

#[test]
fn original_result_binds_key_force_session_and_unknown_queries_never_replay() -> Result<()> {
    let isolated = crate::test_lock::Isolate::new()?;
    let _credentials = memory_keyring();
    let root = isolated.path().canonicalize()?;
    let id = uuid::Uuid::new_v4().to_string();
    let ownership = AuthOwnership::acquire(&root, &root)?;
    assert!(control_keygen(&ownership, &HostAuthIdentity::Absent, &id, &id, false, false, None).is_err());
    assert!(!root.join("session.json").exists());
    let material = host_material()?;
    let mut invalid = material.clone();
    invalid.wrapped_urk = "invalid".into();
    assert!(control_keygen(&ownership, &HostAuthIdentity::Absent, &id, &id, false, false, Some(&invalid)).is_err());
    assert!(load_journal()?.operations.is_empty());
    let local = crate::service::create_local_library(&ownership._root_lock)?;
    let entry = serde_json::from_value::<crate::MemoryEntry>(json!({
        "id":"before-cloud-keygen", "kind":"Context", "title":"Local", "content":"Kept local content",
        "tags":[], "user":"local", "computer":"", "project":"", "emotion":-1,
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z", "parent_id":""
    }))?;
    crate::service::local_memory::create(&local, &entry, || true)?;
    let local_before = local.read_record(&entry.id)?.context("local fixture missing")?;
    let result = control_keygen(&ownership, &HostAuthIdentity::Absent, &id, &id, false, false, Some(&material))?;
    ensure!(result.outcome == HostAuthOutcome::Committed, "synthetic keygen did not commit");
    let local_after = local.read_record(&entry.id)?.context("local fixture lost after keygen")?;
    assert_eq!((local_after.id, local_after.user, local_after.updated_at, local_after.deleted),
        (local_before.id, local_before.user, local_before.updated_at, local_before.deleted));
    assert_eq!(serde_json::to_value(local_after.payload)?, serde_json::to_value(local_before.payload)?);
    assert!(local.local_history(None)?.is_empty());
    let identity = HostAuthIdentity::Unbound { operation_id: id.clone(),
        session_sha256: result.session_sha256.context("fixture digest missing")? };
    let original = std::fs::read(root.join("session.json"))?;
    let before = serde_json::to_vec(&load_journal()?)?;
    assert!(control_keygen(&ownership, &identity, &id, &id, false, false, Some(&invalid)).is_err());
    assert!(control_keygen(&ownership, &identity, &id, &id, false, true, None).is_err());
    let query = control_keygen(&ownership, &identity, &id, &id, false, true, Some(&material))?;
    assert!(query.outcome == HostAuthOutcome::Committed);
    assert_eq!(query.operation_id, id);
    assert!(control_keygen(&ownership, &identity, &id, &id, true, true, None).is_err());
    assert!(control_keygen(&ownership, &identity, &id, "other-key", false, true, None).is_err());
    let unknown = uuid::Uuid::new_v4().to_string();
    assert!(control_keygen(&ownership, &identity, &unknown, &unknown, false, true, None).is_err());
    assert!(control_keygen(&ownership, &HostAuthIdentity::Absent, &id, &id, false, true, None).is_err());
    assert_eq!(std::fs::read(root.join("session.json"))?, original);
    assert_eq!(serde_json::to_vec(&load_journal()?)?, before);
    let mut journal = load_journal()?;
    let record = &journal.operations[0];
    let backend = record.backend.as_deref().context("fixture backend missing")?;
    let secret = crate::keystore::read_imported(&record.alias, "super", backend)?;
    crate::keystore::remove_imported(&record.alias, "super", backend)?;
    verify_locked_auth_identity(&root, &root, &identity)?;
    verify_auth_identity(&root, &root, &identity)?;
    assert_eq!(control_keygen(&ownership, &identity, &id, &id, false, true, Some(&material))?.outcome,
        HostAuthOutcome::Committed);
    crate::keystore::import_credential(&record.alias, "super", &secret)?;
    for phase in [AuthPhase::Admitted, AuthPhase::Prepared, AuthPhase::RolledBack] {
        journal.operations[0].phase = phase;
        save_journal(&mut journal)?;
        assert!(verify_locked_auth_identity(&root, &root, &identity).is_err());
        assert!(control_keygen(&ownership, &identity, &id, &id, false, true, None).is_err());
    }
    journal.operations[0].phase = AuthPhase::Committed;
    save_journal(&mut journal)?;
    std::fs::write(root.join("session.json"), b"{}")?;
    assert!(control_keygen(&ownership, &identity, &id, &id, false, true, None).is_err());
    std::fs::write(root.join("session.json"), original)?;
    journal.operations[0].idempotency_key = "changed-key".into();
    save_journal(&mut journal)?;
    assert!(control_keygen(&ownership, &identity, &id, &id, false, true, None).is_err());
    Ok(())
}

#[test]
fn first_keygen_preserves_a_bound_library_without_source_keys() -> Result<()> {
    let isolated = crate::test_lock::Isolate::new()?;
    let _credentials = memory_keyring();
    let root = isolated.path().canonicalize()?;
    let ownership = AuthOwnership::acquire(&root, &root)?;
    let local = crate::service::create_local_library(&ownership._root_lock)?;
    let scope = crate::auth::RuntimeLibrary::open_local_parent(&ownership._root_lock, &local)?;
    local.bind_after_pull(&scope, "existing-cloud", "http://127.0.0.1:9", &Default::default())?;
    let before = local.sync_destination(&scope)?;
    let operation = uuid::Uuid::new_v4().to_string();
    let material = host_material()?;
    let result = control_keygen(&ownership, &HostAuthIdentity::Absent, &operation, &operation,
        false, false, Some(&material))?;
    assert_eq!(result.outcome, HostAuthOutcome::RolledBack);
    assert!(!root.join("session.json").exists());
    assert_eq!(local.sync_destination(&scope)?, before);
    assert!(local.local_history(None)?.is_empty());
    Ok(())
}
