use super::{parse_rebuild_body, progress_percent, RebuildLease};
use crate::runtime_http::v1::{
    operations::state::{self, Phase},
    transport::RestScope,
};
use axum::{
    body::Body,
    http::{header::CONTENT_TYPE, HeaderMap, HeaderValue, StatusCode},
    response::IntoResponse,
};
use respire_app::{memory::search::Embedder, transport::local::LocalStore};
use serde_json::json;

fn json_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h
}

#[tokio::test]
async fn rebuild_body_enforces_empty_or_json_empty_object_and_media_type() {
    assert!(parse_rebuild_body(&HeaderMap::new(), Body::empty()).await.is_ok());
    assert!(parse_rebuild_body(&json_headers(), Body::empty()).await.is_ok());
    assert!(parse_rebuild_body(&json_headers(), Body::from("{}")).await.is_ok());

    let mut text_headers = HeaderMap::new();
    text_headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        parse_rebuild_body(&text_headers, Body::from("{}")).await.unwrap_err().into_response().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        parse_rebuild_body(&HeaderMap::new(), Body::from("{}")).await.unwrap_err().into_response().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    for bad in ["null", "[]", "\"x\"", "{\"unknown\":1}"] {
        assert_eq!(
            parse_rebuild_body(&json_headers(), Body::from(bad)).await.unwrap_err().into_response().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let oversized = vec![b' '; 33 * 1024];
    assert_eq!(
        parse_rebuild_body(&json_headers(), Body::from(oversized))
            .await
            .unwrap_err()
            .into_response()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[test]
fn local_store_database_path_returns_file_path() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("memories.db");
    let store = LocalStore::open(&db)?;
    assert_eq!(store.database_path().as_deref(), Some(db.as_path()));
    Ok(())
}

#[test]
fn progress_starts_at_zero_and_persists_terminal_result() -> anyhow::Result<()> {
    let job = state::registry()
        .begin(RestScope::receipt_fixture(), "index_rebuild")
        .map_err(|_| anyhow::anyhow!("begin failed"))?;
    assert!(job.start().map_err(|_| anyhow::anyhow!("start failed"))?);
    let entry = job.entry();
    for (done, total, expected) in [(0, 0, 0), (0, 500, 0), (125, 500, 25), (500, 500, 99)] {
        let pct = progress_percent(done, total);
        assert_eq!(pct, expected);
        let _ = entry.progress_status(pct, "index", Some(done as u64), Some(total as u64), None);
        let snap = serde_json::to_value(entry.snapshot().map_err(|_| anyhow::anyhow!("snap"))?)?;
        assert_eq!(snap["progress_percent"], json!(expected));
    }
    job.complete_with_result(json!({"reembedded": 500, "dims": 768}));
    let done_snap = serde_json::to_value(entry.snapshot().map_err(|_| anyhow::anyhow!("snap"))?)?;
    assert_eq!(done_snap["state"], json!("completed"));
    assert_eq!(done_snap["progress_percent"], json!(100));
    assert_eq!(done_snap["result"], json!({"reembedded": 500, "dims": 768}));
    Ok(())
}

#[test]
fn cancellation_before_commit_blocks_finalization_and_retrieval_model() -> anyhow::Result<()> {
    let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("cancel.db");
    let store = LocalStore::open(&db)?;
    let vault = respire_app::auth::ModelSwitchVault::from_session(respire_app::SessionKeys::from_urk([41; 32])?);
    let embedder = respire_app::core_sdk::search::HashingEmbedder::new(8);
    let _ = vault.rebuild_index_with_progress(&store, &embedder, embedder.model_name(), |_, _| Ok(()))?;
    assert_eq!(store.meta_get("retrieval_model")?, None);

    let job = state::registry()
        .begin(RestScope::receipt_fixture(), "index_rebuild")
        .map_err(|_| anyhow::anyhow!("begin failed"))?;
    assert!(job.start().map_err(|_| anyhow::anyhow!("start failed"))?);
    let _ = job.entry().cancel().map_err(|_| anyhow::anyhow!("cancel failed"))?;
    let mut committed = false;
    let err = job
        .commit(true, || {
            crate::model_progress::commit_final(|| {
                store.meta_set("retrieval_model", embedder.model_name())?;
                committed = true;
                Ok(())
            })
        })
        .unwrap_err();
    assert!(err.is::<crate::model_progress::OperationStopped>());
    assert!(!committed);
    assert_eq!(store.meta_get("retrieval_model")?, None);
    job.finish(Phase::Cancelled);
    let snap = serde_json::to_value(job.entry().snapshot().map_err(|_| anyhow::anyhow!("snap"))?)?;
    assert_eq!(snap["state"], json!("cancelled"));
    assert!(snap.get("result").is_none());
    Ok(())
}

#[test]
fn reserved_background_index_tracks_and_cancels_through_commit_final() -> anyhow::Result<()> {
    let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let job = state::registry()
        .begin(RestScope::receipt_fixture(), "index_rebuild")
        .map_err(|_| anyhow::anyhow!("begin failed"))?;
    assert!(job.start().map_err(|_| anyhow::anyhow!("start failed"))?);
    let task_id = job.id().map_err(|_| anyhow::anyhow!("id failed"))?;
    let operation = crate::model_progress::Operation::try_reserve_background_index(task_id.clone())?
        .ok_or_else(|| anyhow::anyhow!("background index slot should be available"))?;
    let worker_job = job.entry();
    let handle = std::thread::spawn(move || -> anyhow::Result<()> {
        let _op = operation;
        _op.enter_thread();
        crate::model_progress::update("index", "m3", 1, Some(2))?;
        crate::model_progress::control(&task_id, true)?;
        assert!(crate::model_progress::update("index", "m3", 2, Some(2))
            .unwrap_err()
            .is::<crate::model_progress::OperationStopped>());
        let mut committed = false;
        let err = job
            .commit(true, || {
                crate::model_progress::commit_final(|| {
                    committed = true;
                    Ok(())
                })
            })
            .unwrap_err();
        assert!(err.is::<crate::model_progress::OperationStopped>());
        assert!(!committed);
        job.finish(Phase::Cancelled);
        Ok(())
    });
    handle.join().map_err(|_| anyhow::anyhow!("worker thread panicked"))??;
    let snap = serde_json::to_value(worker_job.snapshot().map_err(|_| anyhow::anyhow!("snap"))?)?;
    assert_eq!(snap["state"], json!("cancelled"));
    assert!(snap.get("result").is_none());
    Ok(())
}

#[test]
fn admission_gate_allows_single_admit_only() {
    let admission = crate::runtime_http::v1::rest_dispatch::Admission::default();
    admission.begin_prepare_for_test();
    assert!(admission.admit());
    assert!(!admission.admit());
}

#[test]
fn busy_slot_returns_operation_in_progress_without_admitting() -> anyhow::Result<()> {
    let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let scope = RestScope::receipt_fixture();
    let existing = state::registry()
        .begin(scope.clone(), "index_rebuild")
        .map_err(|_| anyhow::anyhow!("begin existing failed"))?;
    assert!(existing.start().map_err(|_| anyhow::anyhow!("start existing failed"))?);
    existing.complete_with_result(json!({"reembedded": 1, "dims": 768}));
    let existing_id = existing.id().map_err(|_| anyhow::anyhow!("id failed"))?;
    let existing_uuid = uuid::Uuid::parse_str(&existing_id)?;

    let _held = crate::model_progress::Operation::try_reserve_background_index("op-held".into())?
        .ok_or_else(|| anyhow::anyhow!("slot should be free"))?;
    for _ in 0..130 {
        let admission = crate::runtime_http::v1::rest_dispatch::Admission::default();
        admission.begin_prepare_for_test();
        let mut store_prepared = false;
        let err = match super::prepare_rebuild_admission(&scope, true, &admission, || {
            store_prepared = true;
            Ok(())
        }) {
            Ok(_) => anyhow::bail!("busy slot must reject"),
            Err(err) => err,
        };
        assert!(!store_prepared, "busy slot must reject before acquiring store/lock");
        assert_eq!(err.into_response().status(), StatusCode::CONFLICT);
        assert!(admission.admit(), "busy rejection must leave admission unclaimed");
    }
    assert!(
        state::registry().lookup(&scope, existing_uuid).is_ok(),
        "busy rejections must not evict existing terminal receipts"
    );
    drop(_held);

    // If store preparation fails after slot/lease reservation, RAII releases both.
    let admission = crate::runtime_http::v1::rest_dispatch::Admission::default();
    admission.begin_prepare_for_test();
    assert!(super::prepare_rebuild_admission::<()>(&scope, true, &admission, || Err(super::unavailable())).is_err());
    assert!(RebuildLease::try_acquire().is_some());
    assert!(crate::model_progress::Operation::try_reserve_background_index("op-after-fail".into())?.is_some());
    Ok(())
}

#[test]
fn device_local_rebuild_uses_scoped_index_root_and_ownership_lock() -> anyhow::Result<()> {
    const CHILD: &str = "RSRS_INDEX_REBUILD_DEVICE_CHILD";
    const TEST_NAME: &str = "runtime_http::v1::operations::index_rebuild::tests::device_local_rebuild_uses_scoped_index_root_and_ownership_lock";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir()?;
        let root_canon = dir.path().canonicalize()?;
        #[cfg(windows)]
        let fixture_root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(&root_canon)?;
        #[cfg(not(windows))]
        let fixture_root = root_canon;
        let result = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(CHILD, "1")
            .env("RSRS_CORE_TEST_MODE", "1")
            .env("RSRS_DATA_DIR", &fixture_root)
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .output()?;
        anyhow::ensure!(
            result.status.success(),
            "device-local rebuild child failed\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        return Ok(());
    }

    use sha2::{Digest, Sha256};
    let root = respire_app::service::data_dir();
    let (password, _urk, salt, wrapped, nonce) = respire_app::auth::new_vault_v4()?;
    std::env::set_var("RSRS_SUPER", &password);
    let session_data = json!({
        "user": "sse-fixture",
        "vault_version": 4,
        "kdf_salt": salt,
        "urk_nonce": nonce,
        "wrapped_urk": wrapped,
    });
    let session = respire_app::auth::write_session_json(&session_data)?;
    respire_app::auth::supply_runtime_session(respire_protocol::credentials::RuntimeUnlock {
        schema_version: respire_protocol::credentials::CREDENTIAL_SCHEMA_V,
        profile: root.canonicalize()?,
        session_sha256: format!("{:x}", Sha256::digest(std::fs::read(&session)?)),
        instance_id: "fixture".into(),
        generation: 1,
        super_password: Some(password.clone()),
        login_password: None,
        legacy_secret: None,
        provider_credentials: Vec::new(),
    })?;
    crate::runtime_http::migrate_fixture_library()?;
    let lock = respire_app::lock::LibraryLock::acquire(&root, std::time::Duration::from_secs(5))?;
    let (target, vault, record, selection) =
        respire_app::auth::with_runtime_library(&root, |_, _, lib| -> anyhow::Result<_> {
            let created = lib.create_device_space(&lock, "rebuild-local".into(), || true, || true)?;
            let val = serde_json::to_value(&created)?;
            let id = val["id"].as_str().ok_or_else(|| anyhow::anyhow!("missing id"))?.to_owned();
            let target = lib.device_space_target(&lock, &id)?;
            let vault = lib.model_switch_vault();
            let store = LocalStore::open_existing(&respire_app::service::database_path(&root)?)?;
            let selection = store.active_selection()?;
            let entry = respire_app::MemoryEntry {
                metadata: Default::default(), unknown_fields: Default::default(),
                id: "device-rebuild-mem".into(), kind: respire_app::Kind::Context, tags: vec![],
                title: "Device rebuild".into(), content: "Rebuild me in device space".into(),
                user: "fixture".into(), computer: "fixture".into(), project: "fixture".into(),
                created_at: "2026-10-27T09:00:00Z".into(), updated_at: "2026-10-27T09:00:00Z".into(),
                emotion: 0.0, parent_id: String::new(), importance: "normal".into(),
                device: "fixture".into(), modified_by: "fixture".into(),
                supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
            };
            let record = respire_protocol::LocalRecord::from_entry(&entry, "fixture");
            Ok((target, vault, record, selection))
        })?
        .ok_or_else(|| anyhow::anyhow!("runtime library unavailable"))??;
    drop(lock);
    let snapshot_dir = |dir: &std::path::Path| -> anyhow::Result<Vec<(std::ffi::OsString, u64)>> {
        let mut items = Vec::new();
        if dir.exists() {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                items.push((entry.file_name(), entry.metadata()?.len()));
            }
            items.sort();
        }
        Ok(items)
    };
    let root_core_index = root.join("core-index");
    let before_core_index = snapshot_dir(&root_core_index)?;

    std::thread::spawn(move || -> anyhow::Result<()> {
        respire_app::core_sdk::profiles::scoped(selection, || -> anyhow::Result<()> {
            vault
                .with_device_space_store(&target, || true, |store| {
                    assert!(store.has_structured_records()?);
                    store.put_record(&record)
                })?
                .ok_or_else(|| anyhow::anyhow!("missing device space"))??;
            struct FixtureIndex;
            impl Embedder for FixtureIndex {
                fn model_name(&self) -> &str { "m3" }
                fn dims(&self) -> usize { 16 }
                fn prepare(&self, entry: &respire_app::MemoryEntry) -> anyhow::Result<respire_app::core_sdk::Prepared> {
                    respire_app::core_sdk::search::HashingEmbedder::new(self.dims()).prepare(entry)
                }
            }
            let embedder = FixtureIndex;
            let (reembedded, device_dir) = vault
                .with_device_space_store(&target, || true, |store| {
                    let count = vault.rebuild_index_with_progress(
                        store,
                        &embedder,
                        embedder.model_name(),
                        |_, _| Ok(()),
                    )?;
                    let dir = store
                        .database_path()
                        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
                    anyhow::Ok((count, dir))
                })?
                .ok_or_else(|| anyhow::anyhow!("missing device space"))??;
            assert_eq!(reembedded, 1);
            let device_index = device_dir
                .ok_or_else(|| anyhow::anyhow!("missing device space dir"))?
                .join("core-index");
            assert!(device_index.exists(), "device-space core-index should be created");
            assert!(std::fs::read_dir(&device_index)?.next().is_some(), "device-space core-index should be non-empty");

            // Revoked authority fails before opening/rebuilding.
            assert!(vault.with_device_space_store(&target, || false, |_| ()).is_err());

            // Foreground preemption releases the progress slot while Rebuild A still holds
            // RebuildLease + device LibraryLock; concurrent rebuild must still return 409.
            let _held_lease = RebuildLease::try_acquire()
                .ok_or_else(|| anyhow::anyhow!("rebuild lease should be free"))?;
            let bg_slot = crate::model_progress::Operation::try_reserve_background_index("op-device-a".into())?
                .ok_or_else(|| anyhow::anyhow!("slot should be free"))?;
            drop(crate::model_progress::Operation::try_reserve_task("fg-switch".into())?);
            drop(bg_slot);
            let nested = vault.with_device_space_store(&target, || true, |_| {
                let admission = crate::runtime_http::v1::rest_dispatch::Admission::default();
                admission.begin_prepare_for_test();
                let mut touched_store = false;
                let err = match super::prepare_rebuild_admission(
                    &RestScope::receipt_fixture(),
                    true,
                    &admission,
                    || {
                        touched_store = true;
                        vault
                            .with_device_space_store(&target, || true, |_| ())
                            .map_err(|_| super::unavailable())?;
                        Ok(())
                    },
                ) {
                    Ok(_) => anyhow::bail!("concurrent device rebuild must reject with 409"),
                    Err(err) => err,
                };
                assert!(!touched_store, "lease must reject before touching device lock");
                assert_eq!(err.into_response().status(), StatusCode::CONFLICT);
                vault.with_device_space_store(&target, || true, |_| ())
            })?;
            assert!(matches!(nested, Some(Err(_))));
            Ok(())
        })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("worker thread panicked"))??;

    let after_core_index = snapshot_dir(&root_core_index)?;
    assert_eq!(
        before_core_index, after_core_index,
        "serving profile core-index must not change during device-space rebuild"
    );
    Ok(())
}
