#![cfg(test)]

use super::*;
use crate::{auth::DeviceSpacePatch, transport::local::LocalStore};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use std::{fs, path::PathBuf};

fn isolated() -> Result<(crate::test_lock::Isolate, PathBuf)> {
    let isolate = crate::test_lock::Isolate::new()?;
    let root = isolate.path().canonicalize()?;
    #[cfg(windows)]
    let root =
        respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(&root)?;
    std::env::set_var("RSRS_DATA_DIR", &root);
    Ok((isolate, root))
}

fn install(
    root: &Path,
    fixture: &Value,
    vector: &Value,
) -> Result<(HostAuthIdentity, HostAuthSessionMaterial)> {
    let bytes = serde_json::to_vec(&json!({"user":"owner", "keyring_account":"synthetic-alias",
        "vault_version":vector["version"], "kdf_salt":fixture["salt"],
        "wrapped_urk":vector["wrapped_urk"], "urk_nonce":vector["nonce"]}))?;
    fs::write(root.join("session.json"), &bytes)?;
    let session_sha256 = hex::encode(Sha256::digest(&bytes));
    let identity = HostAuthIdentity::Bound {
        account_id: hex::encode(Sha256::digest(b"owner")),
        session_sha256: session_sha256.clone(),
    };
    let field = |key: &str| fixture[key].as_str().unwrap().to_owned();
    let factors = match vector["version"].as_u64().unwrap() {
        1 => Factors::V1 {
            password: field("login"),
            account_secret: field("account_secret"),
        },
        2 => Factors::V2 {
            super_password: field("super_password"),
        },
        3 => Factors::V3 {
            super_password: field("super_password"),
            secret_key: field("secret_key"),
        },
        4 => Factors::V4 {
            super_password: field("secret_key"),
        },
        _ => unreachable!(),
    };
    Ok((
        identity,
        HostAuthSessionMaterial {
            session_sha256,
            factors,
        },
    ))
}

const VECTORS: &str = include_str!("../../crypto/fixtures/vault-v1-v4.json");

#[test]
fn one_resolution_for_each_historical_vault_and_namespace() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let fixture: Value = serde_json::from_str(VECTORS)?;
    let vectors = fixture["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 8);
    for vector in vectors {
        let (identity, material) = install(&root, &fixture, vector)?;
        let ownership = AuthOwnership::try_acquire(&root, &root)?;
        let source = Source {
            installation: &root,
            profile: &root,
            identity: &identity,
            aliases: &BTreeMap::new(),
            selected: None,
        };
        let mut calls = 0;
        let result = prepare(
            &ownership,
            &source,
            true,
            || {
                calls += 1;
                Ok(material)
            },
            |keys, aliases, selected| {
                assert!(aliases.is_empty() && selected.is_none());
                keys.decrypt_content(
                    vector["ciphertext"].as_str().unwrap(),
                    vector["nonce"].as_str().unwrap(),
                )
            },
        )?;
        assert_eq!(calls, 1);
        assert_eq!(result.as_deref(), Some("Golden legacy memory."));
    }
    Ok(())
}

fn seed(path: &Path, id: &str, keys: &SessionKeys) -> Result<()> {
    let mut record = crate::StoredMemory::new_pending(id.to_owned(), "owner".into());
    (record.nonce, record.ciphertext) = keys.encrypt_content(id)?;
    assert!(LocalStore::open(path)?.put_inner(&record, true)?);
    Ok(())
}

fn pending(path: &Path, keys: &SessionKeys) -> Result<(Vec<rusqlite::types::Value>, String)> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare("SELECT * FROM sync_outbox ORDER BY seq")?;
    let mut rows = query.query([])?;
    let row = rows.next()?.context("missing pending edit")?;
    assert_eq!(row.get::<_, String>("state")?, "pending");
    let content = keys.decrypt_content(
        row.get_ref("ciphertext")?.as_str()?,
        row.get_ref("nonce")?.as_str()?,
    )?;
    let cells = (0..row.as_ref().column_count())
        .map(|index| row.get(index))
        .collect::<rusqlite::Result<_>>()?;
    assert!(rows.next()?.is_none());
    Ok((cells, content))
}

#[test]
fn preserves_three_queues_and_never_substitutes_parent() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let fixture: Value = serde_json::from_str(VECTORS)?;
    let vector = &fixture["vectors"][7];
    let (identity, material) = install(&root, &fixture, vector)?;
    let original = fs::read(root.join("session.json"))?;
    let keys = SessionKeys::from_urk([42; 32])?;
    let parent = root.join("rsrs.db");
    seed(&parent, "parent", &keys)?;
    let ownership = AuthOwnership::try_acquire(&root, &root)?;
    let (_, _, lock) = ownership.legacy_source(&identity)?;
    let library = RuntimeLibrary::legacy(&keys, "owner", &root);
    let catalog = root.join(".respire-local-spaces-v1");
    let create = |name: &str, active| -> Result<(String, PathBuf)> {
        let (id, _) = library
            .create_device_space(lock, format!("original {name}"), || true, || true)?
            .into_legacy_alias();
        library
            .patch_device_space(
                lock,
                &id,
                DeviceSpacePatch {
                    name: Some(name.into()),
                    active: Some(active),
                },
                || true,
            )?
            .unwrap();
        let path = catalog.join(&id).join("onememory.db");
        seed(&path, name, &keys)?;
        Ok((id, path))
    };
    let (alpha, a) = create("alpha", false)?;
    let (beta, b) = create("beta", true)?;
    let aliases = BTreeMap::from([
        (alpha.clone(), "alpha".into()),
        (beta.clone(), "beta".into()),
    ]);
    let source = Source {
        installation: &root,
        profile: &root,
        identity: &identity,
        aliases: &aliases,
        selected: Some(&beta),
    };
    let queues = |keys: &SessionKeys| -> Result<_> {
        Ok([
            pending(&parent, keys)?,
            pending(&a, keys)?,
            pending(&b, keys)?,
        ])
    };
    let before = queues(&keys)?;
    assert_eq!(
        before.each_ref().map(|row| row.1.as_str()),
        ["parent", "alpha", "beta"]
    );
    let mut calls = 0;
    let verified = prepare(
        &ownership,
        &source,
        true,
        || {
            calls += 1;
            Ok(material.clone())
        },
        |keys, names, selected| {
            assert_eq!(names, &aliases);
            assert_eq!(selected, Some(beta.as_str()));
            queues(keys)
        },
    )?;
    assert_eq!(calls, 1);
    assert_eq!(verified.as_ref(), Some(&before));
    let reject = |_: &SessionKeys, _: &BTreeMap<String, String>, _: Option<&str>| -> Result<()> {
        panic!("unverified conversion")
    };
    assert!(prepare(&ownership, &source, false, || panic!(), reject)?.is_none());
    let other = Source {
        installation: &catalog,
        ..source
    };
    assert!(prepare(&ownership, &other, true, || panic!(), reject).is_err());
    let parent_only = Source {
        selected: None,
        ..source
    };
    assert!(prepare(
        &ownership,
        &parent_only,
        true,
        || Ok(material.clone()),
        reject
    )
    .is_err());
    let mut changed = aliases.clone();
    changed.insert(alpha.clone(), "different alias".into());
    let renamed = Source {
        aliases: &changed,
        ..source
    };
    assert!(prepare(&ownership, &renamed, true, || Ok(material.clone()), reject).is_err());
    let journal = root.join(".login-recovery.json");
    let active = serde_json::to_vec(&json!({"directory": root, "alias":"owner",
        "backends":[], "directory_existed":true}))?;
    fs::write(&journal, &active)?;
    let blocked = prepare(&ownership, &source, true, || panic!(), reject).unwrap_err();
    assert_eq!(blocked.to_string(), "login recovery is pending");
    assert_eq!(fs::read(&journal)?, active);
    fs::remove_file(journal)?;
    assert!(prepare(
        &ownership,
        &source,
        true,
        || {
            fs::write(root.join("session.json"), b"{}")?;
            Ok(material.clone())
        },
        reject
    )
    .is_err());
    fs::write(root.join("session.json"), &original)?;
    let wrong = HostAuthIdentity::Bound {
        account_id: hex::encode(Sha256::digest(b"other")),
        session_sha256: material.session_sha256.clone(),
    };
    for identity in [&wrong, &HostAuthIdentity::Absent] {
        assert!(prepare(
            &ownership,
            &Source { identity, ..source },
            true,
            || panic!(),
            reject
        )
        .is_err());
    }
    for value in ["", &crate::memory::crypto::generate_secret_key()] {
        let mut invalid = material.clone();
        invalid.factors = Factors::V4 {
            super_password: value.into(),
        };
        assert!(prepare(&ownership, &source, true, || Ok(invalid), reject).is_err());
    }
    assert!(prepare(
        &ownership,
        &source,
        true,
        || anyhow::bail!("denied"),
        reject
    )
    .is_err());
    assert_eq!(
        library.active_device_space(lock)?.as_deref(),
        Some(beta.as_str())
    );
    for id in [&alpha, &beta] {
        let path = catalog.join(id).join("owner.receipt");
        let hidden = path.with_extension("held");
        fs::rename(&path, &hidden)?;
        assert!(prepare(&ownership, &source, true, || Ok(material.clone()), reject).is_err());
        fs::rename(hidden, path)?;
    }
    assert_eq!(
        library.active_device_space(lock)?.as_deref(),
        Some(beta.as_str())
    );
    assert_eq!(queues(&keys)?, before);
    assert_eq!(fs::read(root.join("session.json"))?, original);
    Ok(())
}
