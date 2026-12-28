//! Native process stops at the existing multi-store publication callbacks.
#![cfg(test)]
use super::*;

fn signal(case: &Path, marker: &str) -> Result<()> {
    fs::write(case.join("handoff-boundary"), marker)?;
    let mut line = String::new();
    ensure!(
        std::io::stdin().read_line(&mut line)? != 0,
        "parent closed control pipe"
    );
    Ok(())
}

#[test]
#[ignore = "run only through preview-handoff-rehearsal.py"]
fn synthetic_child() -> Result<()> {
    let case = std::env::current_dir()?.canonicalize()?;
    let action = std::env::var("PREVIEW_411_HANDOFF_ACTION")?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).canonicalize()?;
    ensure!(
        case.starts_with(&target) && case != target,
        "isolated case required"
    );
    if action == "prepare" {
        let fx = Fixture::new()?;
        let lock = LibraryLock::try_acquire(&fx.root)?;
        let area = LocalSpaceNamespace::open(&fx.root)?;
        let stores: Vec<_> = fx
            .aliases
            .iter()
            .map(|(raw, name)| {
                json!({
                    "space":raw,"name":name,"path":fx.root.join(".respire-local-spaces-v1")
                        .join(raw).join("onememory.db")
                })
            })
            .chain(std::iter::once(json!({"space":"parent","name":"parent",
            "path":fx.root.join("rsrs.db")})))
            .collect();
        let session: Value = serde_json::from_slice(&fs::read(fx.root.join("session.json"))?)?;
        let HostAuthVaultFactors::V4 { super_password } = &fx.material.factors else {
            anyhow::bail!("V4 fixture required")
        };
        let keys = SessionKeys::unlock_v4(
            super_password,
            session["kdf_salt"].as_str().context("salt")?,
            session["wrapped_urk"].as_str().context("wrapped key")?,
            session["urk_nonce"].as_str().context("nonce")?,
        )?;
        let mut records = BTreeMap::new();
        for source in &stores {
            let name = source["name"].as_str().context("alias")?;
            let db = read(Path::new(source["path"].as_str().context("database")?))?;
            let (user, stamp, deleted, cipher, nonce): (String, String, bool, String, String) = db
                .query_row(
                    "SELECT user,updated_at,deleted,ciphertext,nonce FROM memories WHERE id=?1",
                    [name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?;
            let payload: respire_protocol::PayloadV2 =
                serde_json::from_str(&keys.decrypt_content(&cipher, &nonce)?)?;
            records.insert(name, json!({"id":name,"user":user,"updated_at":stamp,"deleted":deleted,"payload":payload}));
        }
        fs::write(
            case.join("handoff.json"),
            serde_json::to_vec_pretty(&json!({
                "root":fx.root,"active":fx.active,"aliases":fx.aliases,"stores":stores,
            "sessionSha256":digest(fs::read(fx.root.join("session.json"))?),"records":records
            }))?,
        )?;
        signal(&case, "seeded")?;
        let boundary: usize = std::env::var("PREVIEW_411_HANDOFF_BOUNDARY")?.parse()?;
        ensure!(boundary <= 4, "unknown publication boundary");
        let index = std::cell::Cell::new(0);
        lock.run_preview(&fx.request(), Some(&fx.material), &|| {
            if Journal::read(&area)?.is_some_and(|j| j.phase == Phase::Publishing) {
                if index.get() == boundary {
                    signal(&case, &format!("publishing-{boundary}"))?;
                    anyhow::bail!("parent did not terminate publication child");
                }
                index.set(index.get() + 1);
            }
            Ok(())
        })?;
        anyhow::bail!("publication boundary was missed")
    }
    let metadata: Value = serde_json::from_slice(&fs::read(case.join("handoff.json"))?)?;
    let root = PathBuf::from(metadata["root"].as_str().context("missing root")?);
    ensure!(root.starts_with(&case), "fixture escaped its case");
    std::env::set_var("RSRS_DATA_DIR", &root);
    ensure!(
        digest(fs::read(root.join("session.json"))?) == metadata["sessionSha256"],
        "session changed across process stop"
    );
    let lock = LibraryLock::try_acquire(&root)?;
    if action == "pending" {
        assert!(lock.preview_migration_pending()?);
        assert!(RuntimeLibrary::local_profile_owner(&root).is_err());
        assert!(auth::with_runtime_library(&root, |_, _, _| ()).is_err());
        return Ok(());
    }
    if action == "refuse" {
        let error = lock.migrate_selected_preview(|| false).unwrap_err();
        fs::write(case.join("refusal.txt"), format!("{error:#}"))?;
        assert!(lock.preview_migration_pending()?);
        return Ok(());
    }
    assert!(matches!(action.as_str(), "resume" | "verify"));
    let scope = lock.migrate_selected_preview(|| false)?;
    assert!(!lock.preview_migration_pending()?);
    assert_eq!(scope, lock.migrate_selected_preview(|| false)?);
    let selected = auth::with_runtime_library(&root, |owner, _, library| -> Result<Value> {
        assert_eq!(owner, "alice");
        assert_eq!(
            library.active_device_space(&lock)?.as_deref(),
            metadata["active"].as_str()
        );
        let aliases = library
            .list_device_spaces(&lock)?
            .into_iter()
            .map(|space| space.into_legacy_alias())
            .collect::<BTreeMap<_, _>>();
        assert_eq!(serde_json::to_value(aliases)?, metadata["aliases"]);
        let parent = LocalStore::open_preview(&root.join("rsrs.db"))?;
        library.with_selected_local_store(&lock, &parent, |store, selected| {
            assert_eq!(selected.space, metadata["active"]);
            let record = store
                .read_record("beta")?
                .context("missing selected beta record")?;
            assert_eq!(record.payload.content, "legacy data");
            assert_eq!(
                serde_json::to_value(&record.payload)?,
                metadata["records"]["beta"]["payload"]
            );
            assert!(store.read_record("alpha")?.is_none());
            assert!(store.read_record("parent")?.is_none());
            Ok(json!({"scope":selected,"content":record.payload.content}))
        })
    })?
    .context("missing local authority")??;
    for source in metadata["stores"].as_array().context("missing stores")? {
        let path = PathBuf::from(source["path"].as_str().context("missing path")?);
        let name = source["name"].as_str().context("missing alias")?;
        let store = LocalStore::open_preview(&path)?;
        let record = store
            .read_record(name)?
            .context("missing migrated record")?;
        assert_eq!(record.payload.content, "legacy data");
        assert_eq!(
            json!({"id":record.id,"user":record.user,"updated_at":record.updated_at,
            "deleted":record.deleted,"payload":record.payload}),
            metadata["records"][name]
        );
        let receipt: Value = serde_json::from_str(
            &store
                .meta_get(&format!("v1_memory_receipt_{}", digest(name)))?
                .context("missing write receipt")?,
        )?;
        assert_eq!(receipt["item"]["content"], "legacy data");
        assert_eq!(receipt["memory_id"], name);
        assert!(receipt["snapshot"].is_object());
    }
    fs::write(
        case.join(format!("{action}.json")),
        serde_json::to_vec_pretty(&json!({
            "scope":scope,"selected":selected,"keyless":true,"migrationPending":false
        }))?,
    )?;
    Ok(())
}
