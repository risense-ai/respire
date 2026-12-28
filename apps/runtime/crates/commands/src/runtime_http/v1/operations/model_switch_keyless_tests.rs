#![cfg(test)]

use super::*;
use crate::{model_progress, rpc_serve};
use respire_app::{auth, core_sdk::profiles, MemoryTransport};
use std::cell::Cell;

pub(super) fn remove_credentials() -> Result<()> {
    auth::clear_runtime_session()?;
    std::env::remove_var("RSRS_SUPER");
    fs::remove_file(service::data_dir().join("session.json"))?;
    assert!(!auth::runtime_vault_available()?);
    Ok(())
}

pub(super) fn records(store: &LocalStore) -> Result<Vec<Value>> {
    let mut rows = store.all(true)?;
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows.into_iter().map(|row| {
        let record = store.read_record(&row.id)?.context("missing fixture record")?;
        Ok(json!({
            "id":record.id, "owner":record.user, "updated_at":record.updated_at,
            "deleted":record.deleted, "payload":record.payload,
        }))
    }).collect()
}

pub(super) async fn check_nonshadow(app: &Router) -> Result<()> {
    assert!(!auth::runtime_vault_available()?);
    assert!(!service::data_dir().join("session.json").exists());
    let store = LocalStore::open_existing(&service::database_path(&service::data_dir())?)?;
    let incumbent = store.active_selection()?.context("incumbent selection")?;
    let mut target = incumbent.clone();
    assert!(!rpc_serve::shadow_target(&store, &mut target)?, "must exercise non-shadow entry");
    let before = records(&store)?;
    probe_model(MODEL, "quantized", "cpu")?;
    let operation = accept(app, MODEL).await?;
    finish(app, &operation, "completed").await?;
    assert_eq!(store.active_generation_key()?, incumbent.generation);
    assert_eq!(records(&store)?, before);

    let task = shadow::legacy_start("model.switch", vec![json!({
        "model":MODEL, "backend":"onnx", "engine":"cpu", "variant":"quantized"
    }).to_string()])?;
    shadow::finish_legacy(&task).await?;
    assert_eq!(store.active_generation_key()?, incumbent.generation);
    assert_eq!(records(&store)?, before);
    store.queue_selection(&incumbent, "keyless-resume")?;
    let task = shadow::legacy_start("model.resume", Vec::new())?;
    shadow::finish_legacy(&task).await?;
    assert_eq!(store.active_generation_key()?, incumbent.generation);
    assert_eq!(records(&store)?, before);
    check_failure_preserves_source(&store, &incumbent)?;
    assert!(!auth::runtime_vault_available()?);
    Ok(())
}

fn check_failure_preserves_source(store: &LocalStore, incumbent: &profiles::Selection) -> Result<()> {
    let vault = auth::with_runtime_library(&service::data_dir().canonicalize()?, |_, _, lib| {
        lib.model_switch_vault()
    })?.context("missing keyless authority")?;
    for failure in ["index", "commit"] {
        let mut source = None;
        for row in store.all(false)? {
            let record = store.read_record(&row.id)?.context("fixture source")?;
            if record.payload.importance != "trivial" {
                source = Some(record);
                break;
            }
        }
        let mut record = source.context("non-diary fixture row")?;
        record.payload.content.push_str(" keyless failure coverage");
        store.put_record(&record)?;
        let before = records(store)?;
        let selected = serde_json::to_value(store.active_selection()?)?;
        let task = format!("keyless-failure-{failure}");
        let reservation = rpc_serve::ModelSwitchReservation::reserve_switch(task.clone(), incumbent)?
            .context("model slot unavailable")?;
        reservation.enter();
        let _scope = model_progress::TaskScope::new(Some(task.clone()));
        let reached = Cell::new(false);
        let mut target = incumbent.clone();
        let error = rpc_serve::run_model_switch(
            store, &vault, &task, &mut target, || Ok(()),
            |phase, done, _| {
                if phase == "switch-index" && done > 0 {
                    reached.set(true);
                    anyhow::ensure!(failure != "index", "injected index failure");
                }
                Ok(())
            },
            |final_commit, action| {
                anyhow::ensure!(!(final_commit && failure == "commit"), "injected commit failure");
                action()
            },
        ).unwrap_err();
        assert!(reached.get(), "failure must follow structured indexing: {error:#}");
        assert!(format!("{error:#}").contains(&format!("injected {failure} failure")));
        assert_eq!(records(store)?, before);
        assert_eq!(serde_json::to_value(store.active_selection()?)?, selected);
        assert_eq!(store.active_generation_key()?, incumbent.generation);
        assert!(store.pending_selection()?.is_none());
        assert!(!auth::runtime_vault_available()?);
    }
    Ok(())
}
