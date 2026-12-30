//! Prepare converted entries and import them through the shared local writer.
//!
//! Extract is a raw ingester: it does not judge or place memories. Entries land
//! exactly as the converter wrote them (roots unless `--parent` was given), and a
//! later AI-driven tidy attaches them. Mirrors `service::import_json`'s write
//! path (prepare each entry with BGE, batch import, one auto-sync) with a per-entry
//! progress callback.

use std::collections::HashMap;

use anyhow::Result;

use crate::memory::model::MemoryEntry;
use crate::memory::search::Embedder;
#[cfg(test)]
use crate::service::App;
use crate::transport::local::LocalStore;
use crate::transport::MemoryTransport;

/// Entries written per committed chunk, so a long import yields the SQLite write
/// lock periodically instead of holding it for the whole batch.
const IMPORT_CHUNK: usize = 25;

/// Import result: rows written, and per input entry whether it is done (written,
/// or intentionally skipped because the stored row is deleted).
pub struct ImportOutcome {
    pub imported: usize,
    pub completed: Vec<bool>,
}

/// Prepare every entry, then import them in committed chunks, then auto-sync once.
///
/// `parent_spec` (id / 8-char prefix / tree or anchor title) is an optional
/// pre-attach: when non-empty it is resolved and applied to entries that have no
/// parent. When empty, entries stay as-is (roots) for a later tidy.
///
/// `progress(done, total)` runs as each entry is prepared (the slow embedding step,
/// performed with no database lock held) and the count is reused for the writes.
/// `on_commit(start, completed)` runs after each chunk commits, so the caller can
/// persist its import cursor between chunks — a failure then resumes from the last
/// committed chunk instead of re-importing from the start.
///
/// Re-import never clobbers user work: a session whose row was deleted is skipped
/// (never resurrected), and an existing row keeps its tidy parent and any edited
/// title. The last-write-wins path also refuses to overwrite a row with unpushed
/// local edits, and that entry is reported as not completed.
pub fn import_entries<F, G>(
    entries: &mut [MemoryEntry],
    parent_spec: &str,
    progress: F,
    on_commit: G,
) -> Result<ImportOutcome>
where
    F: FnMut(usize, usize),
    G: FnMut(usize, &[bool]) -> Result<()>,
{
    if entries.is_empty() {
        return Ok(ImportOutcome {
            imported: 0,
            completed: Vec::new(),
        });
    }
    crate::auth::RuntimeLibrary::with_import_owner(|owner, profile, current| {
        let (opened, store) = crate::service::open_store_with_profile()?;
        anyhow::ensure!(opened.canonicalize()? == profile, "session import profile changed");
        let embedder = crate::memory::bge::BgeEmbedder::load_model(&store.retrieval_model()?)?;
        crate::service::notify_index();
        import_entries_into_store(&store, owner, Some(&embedder), entries, parent_spec,
            progress, on_commit, current, crate::service::notify_autosync)
    })
}

/// Store-scoped session import supporting deferred indexing (`embedder: None`)
/// and a pre-write admission check.
pub fn import_entries_into_store<F, G, A, H, E>(
    store: &LocalStore,
    owner: &str,
    embedder: Option<&E>,
    entries: &mut [MemoryEntry],
    parent_spec: &str,
    mut progress: F,
    mut on_commit: G,
    mut admit: A,
    on_any_commit: H,
) -> Result<ImportOutcome>
where
    F: FnMut(usize, usize),
    G: FnMut(usize, &[bool]) -> Result<()>,
    A: FnMut() -> Result<bool>,
    H: FnOnce(),
    E: Embedder,
{
    if entries.is_empty() {
        return Ok(ImportOutcome {
            imported: 0,
            completed: Vec::new(),
        });
    }
    let spec = parent_spec.trim();
    if !spec.is_empty() {
        let all = store.all(false)?;
        let parent = crate::service::resolve_prefix(&all, spec)?;
        for entry in entries.iter_mut() {
            if entry.parent_id.is_empty() {
                entry.parent_id = parent.clone();
            }
        }
    }
    // Phase 1: prepare every entry with no database write, so the slow embedding does
    // not hold the SQLite write lock.
    let mut existing = HashMap::new();
    for entry in entries.iter() {
        if !existing.contains_key(&entry.id) {
            existing.insert(entry.id.clone(), store.entry_record(&entry.id)?);
        }
    }
    let total = entries.len();
    let mut completed = vec![false; total];
    let mut prepared = Vec::with_capacity(total);
    for (index, entry) in entries.iter_mut().enumerate() {
        let previous = existing.get(&entry.id).and_then(Option::as_ref);
        if let Some(previous) = previous {
            if previous.memory.deleted {
                completed[index] = true;
                prepared.push(None);
                progress(index + 1, total);
                continue;
            }
            if entry.parent_id.is_empty() {
                entry.parent_id = previous.entry.parent_id.clone();
            }
            entry.title = previous.entry.title.clone();
        }
        crate::metadata_gate::ensure_write(store, entry)?;
        let artifact = match embedder {
            Some(e) => crate::service::prepare_local_artifact(e, entry)?,
            None => Vec::new(),
        };
        prepared.push(Some((previous.map(|record| record.version), artifact)));
        progress(index + 1, total);
    }
    if !admit()? {
        anyhow::bail!("request cancelled");
    }
    // Phase 2: write in committed chunks, so the write lock is held only briefly
    // per chunk and other writers can interleave between chunks.
    let mut committed = false;
    let result = (|| {
        let mut imported = 0usize;
        let mut start = 0usize;
        while start < total {
            let end = (start + IMPORT_CHUNK).min(total);
            let flags = store.write_transaction(|| {
                let mut flags = vec![false; end - start];
                for (offset, plan) in prepared[start..end].iter().enumerate() {
                    if let Some((version, artifact)) = plan {
                        flags[offset] = store.put_session_import(&entries[start + offset], owner, *version, artifact)?;
                    }
                }
                anyhow::ensure!(admit()?, "request cancelled");
                Ok(flags)
            })?;
            committed = true;
            for (offset, wrote) in flags.iter().enumerate() {
                if *wrote {
                    completed[start + offset] = true;
                    imported += 1;
                }
            }
            on_commit(start, &completed[start..end])?;
            start = end;
        }
        Ok(ImportOutcome {
            imported,
            completed,
        })
    })();
    // A later transaction or cursor error must not suppress notifications for
    // earlier commits. Preserve the original Result after this single cleanup.
    if committed {
        on_any_commit();
    }
    result
}

#[cfg(test)]
fn import_entries_with_app<F, G, H>(
    app: &App,
    entries: &mut [MemoryEntry],
    parent_spec: &str,
    progress: F,
    on_commit: G,
    auto_sync: H,
) -> Result<ImportOutcome>
where
    F: FnMut(usize, usize),
    G: FnMut(usize, &[bool]) -> Result<()>,
    H: FnOnce(),
{
    import_entries_into_store(
        &app.store,
        "fixture-library-owner",
        Some(&app.embedder),
        entries,
        parent_spec,
        progress,
        on_commit,
        || Ok(true),
        auto_sync,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_import::{session_entry, ConvertOptions, Session};
    use std::cell::Cell;

    fn fixture(count: usize) -> Result<(crate::test_lock::Isolate, App, Vec<MemoryEntry>)> {
        let isolate = crate::test_lock::Isolate::new()?;
        let app = App {
            keys: crate::memory::SessionKeys::from_urk([7; 32])?,
            store: crate::transport::local::LocalStore::open_plaintext(&isolate.path().join("fixture.db"))?,
            embedder: Box::new(crate::memory::search::HashingEmbedder::default()),
        };
        let entries = (0..count)
            .map(|index| {
                let mut entry = session_entry(
                    &Session {
                        platform: "fixture".into(),
                        id: index.to_string(),
                        first_user_message: "synthetic import regression".into(),
                        updated_at: Some("2026-10-11T00:00:00.000Z".into()),
                        ..Default::default()
                    },
                    &ConvertOptions::default(),
                );
                entry.id = format!("fixture-{index:03}");
                entry
            })
            .collect();
        Ok((isolate, app, entries))
    }

    fn inject_failure(isolate: &crate::test_lock::Isolate, index: usize) -> Result<()> {
        let connection = rusqlite::Connection::open(isolate.path().join("fixture.db"))?;
        connection.execute_batch(&format!(
            "CREATE TRIGGER fail_import BEFORE INSERT ON memories \
             WHEN NEW.id = 'fixture-{index:03}' \
             BEGIN SELECT RAISE(ABORT, 'synthetic chunk failure'); END;"
        ))?;
        Ok(())
    }

    #[test]
    fn later_transaction_failure_syncs_only_committed_chunk() -> Result<()> {
        let (isolate, app, mut entries) = fixture(51)?;
        inject_failure(&isolate, 26)?;
        let syncs = Cell::new(0);
        let mut cursor = Vec::new();
        let result = import_entries_with_app(
            &app,
            &mut entries,
            "",
            |_, _| {},
            |start, flags| {
                cursor.push((start, flags.to_vec()));
                Ok(())
            },
            || syncs.set(syncs.get() + 1),
        );
        let error = match result {
            Err(error) => error,
            Ok(_) => anyhow::bail!("second chunk should fail"),
        };
        assert!(
            error.downcast_ref::<rusqlite::Error>().is_some(),
            "original SQLite error retained"
        );
        assert!(error.to_string().contains("synthetic chunk failure"));
        let rows = app.store.all(true)?;
        assert_eq!(rows.len(), 25);
        assert!(rows.iter().all(|row| row.id.as_str() < "fixture-025"));
        assert_eq!(cursor, vec![(0, vec![true; 25])]);
        assert_eq!(syncs.get(), 1);
        Ok(())
    }

    #[test]
    fn first_transaction_failure_neither_advances_cursor_nor_syncs() -> Result<()> {
        let (isolate, app, mut entries) = fixture(51)?;
        inject_failure(&isolate, 1)?;
        let syncs = Cell::new(0);
        let callbacks = Cell::new(0);
        let result = import_entries_with_app(
            &app,
            &mut entries,
            "",
            |_, _| {},
            |_, _| {
                callbacks.set(callbacks.get() + 1);
                Ok(())
            },
            || syncs.set(syncs.get() + 1),
        );
        assert!(result.is_err());
        assert!(app.store.all(true)?.is_empty());
        assert_eq!(callbacks.get(), 0);
        assert_eq!(syncs.get(), 0);
        Ok(())
    }

    #[test]
    fn successful_import_syncs_once_and_retry_creates_no_duplicates() -> Result<()> {
        let (_isolate, app, mut entries) = fixture(51)?;
        entries[0].user = "foreign-payload-author".into();
        let syncs = Cell::new(0);
        let mut starts = Vec::new();
        let outcome = import_entries_with_app(
            &app,
            &mut entries,
            "",
            |_, _| {},
            |start, flags| {
                assert!(flags.iter().all(|flag| *flag));
                starts.push(start);
                Ok(())
            },
            || syncs.set(syncs.get() + 1),
        )?;
        assert_eq!(outcome.imported, 51);
        assert_eq!(outcome.completed, vec![true; 51]);
        assert_eq!(starts, vec![0, 25, 50]);
        assert_eq!(syncs.get(), 1);
        let imported = app.store.entry_record(&entries[0].id)?.ok_or_else(||anyhow::anyhow!("imported row"))?;
        assert_eq!(imported.memory.user,"fixture-library-owner");
        assert_eq!(imported.entry.user,"foreign-payload-author");
        let retry =
            import_entries_with_app(&app, &mut entries, "", |_, _| {}, |_, _| Ok(()), || {})?;
        assert_eq!(retry.imported, 0);
        assert_eq!(app.store.all(true)?.len(), 51);
        Ok(())
    }

    #[test]
    fn callback_failure_stops_after_commit_and_keeps_original_error() -> Result<()> {
        let (_isolate, app, mut entries) = fixture(51)?;
        let syncs = Cell::new(0);
        let callbacks = Cell::new(0);
        let result = import_entries_with_app(
            &app,
            &mut entries,
            "",
            |_, _| {},
            |_, flags| {
                assert!(flags.iter().all(|flag| *flag));
                callbacks.set(callbacks.get() + 1);
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "synthetic cursor failure",
                )
                .into())
            },
            || syncs.set(syncs.get() + 1),
        );
        let error = match result {
            Err(error) => error,
            Ok(_) => anyhow::bail!("callback should fail"),
        };
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::PermissionDenied)
        );
        assert_eq!(callbacks.get(), 1);
        assert_eq!(app.store.all(true)?.len(), 25);
        assert_eq!(syncs.get(), 1);
        Ok(())
    }

    #[test]
    fn empty_input_does_not_open_app_or_call_callbacks() -> Result<()> {
        let progress_calls = Cell::new(0);
        let commit_calls = Cell::new(0);
        let outcome = import_entries(
            &mut [],
            "",
            |_, _| progress_calls.set(progress_calls.get() + 1),
            |_, _| {
                commit_calls.set(commit_calls.get() + 1);
                Ok(())
            },
        )?;
        assert_eq!(progress_calls.get(), 0);
        assert_eq!(commit_calls.get(), 0);
        assert_eq!(outcome.imported, 0);
        assert!(outcome.completed.is_empty());
        Ok(())
    }

    #[test]
    fn concurrent_delete_is_not_overwritten_by_content_versioned_refresh() -> Result<()> {
        let (_isolate, app, mut entries) = fixture(1)?;
        import_entries_with_app(&app, &mut entries, "", |_, _| {}, |_, _| Ok(()), || {})?;
        let id = entries[0].id.clone();
        let mut refresh = session_entry(
            &Session {
                platform: "hermes".into(),
                id: "refresh".into(),
                first_user_message: "changed source summary".into(),
                ..Default::default()
            },
            &ConvertOptions::default(),
        );
        refresh.id = id.clone();
        let mut deletion_result = Ok(());
        let outcome = import_entries_with_app(
            &app,
            &mut [refresh],
            "",
            |_, _| {
                deletion_result = app.store.forget(&id).map(|_| ());
            },
            |_, _| Ok(()),
            || {},
        )?;
        deletion_result?;
        assert_eq!(outcome.imported, 0);
        assert_eq!(
            outcome.completed,
            vec![false],
            "rejected refresh stays retryable"
        );
        assert!(app.store.all(true)?[0].deleted);
        Ok(())
    }

    fn edit_fixture_body(app: &App, id: &str) -> Result<String> {
        let stored = app.store.entry_record(id)?
            .ok_or_else(|| anyhow::anyhow!("fixture row missing"))?;
        let mut entry = stored.entry;
        entry.content = "synthetic unsynced user edit".into();
        entry.updated_at = app.store.edit_stamp(id)?;
        let artifact = app.embedder.prepare(&entry)?.artifact;
        app.store.put_entry(&entry, &entry.user, &entry.updated_at, false, Some(stored.version), &artifact)?;
        Ok(entry.updated_at)
    }

    #[test]
    fn sqlite_refresh_preserves_existing_unsynced_body_for_force_and_source_change() -> Result<()> {
        for changed in [false, true] {
            let (_isolate, app, mut entries) = fixture(1)?;
            import_entries_with_app(&app, &mut entries, "", |_, _| {}, |_, _| Ok(()), || {})?;
            let id = entries[0].id.clone();
            app.store.clear_dirty(&id)?;
            let edited_stamp = edit_fixture_body(&app, &id)?;
            let existing = app.store.entry_record(&id)?.ok_or_else(||anyhow::anyhow!("edited row"))?;
            app.store.put_entry(&existing.entry,"preserved-library-owner",&existing.memory.updated_at,
                false,Some(existing.version),&existing.memory.local_artifact)?;
            let mut refresh = session_entry(
                &Session {
                    platform: "hermes".into(),
                    id: "fixture".into(),
                    first_user_message: if changed {
                        "changed source"
                    } else {
                        "synthetic import regression"
                    }
                    .into(),
                    ..Default::default()
                },
                &ConvertOptions::default(),
            );
            refresh.id = id.clone();
            refresh.updated_at = crate::transport::timestamp_after(Some(&edited_stamp))?;
            let mut flags = Vec::new();
            let outcome = import_entries_with_app(
                &app,
                &mut [refresh],
                "",
                |_, _| {},
                |_, completed| {
                    flags.extend_from_slice(completed);
                    Ok(())
                },
                || {},
            )?;
            assert_eq!(outcome.imported, 0);
            assert_eq!(flags, vec![false]);
            let stored = app.store.all(true)?;
            assert_eq!(
                app.store.entry_record(&stored[0].id)?.unwrap().entry.content,
                "synthetic unsynced user edit"
            );
            // After synchronization clears the pending edit, explicit/source
            // refresh can replace the body while keeping edited title/parent.
            app.store.clear_dirty(&id)?;
            let mut retry = entries[0].clone();
            retry.updated_at = crate::transport::timestamp_after(Some(&edited_stamp))?;
            retry.content = "synthetic refreshed source body".into();
            retry.user = "different-payload-author".into();
            let accepted =
                import_entries_with_app(&app, &mut [retry], "", |_, _| {}, |_, _| Ok(()), || {})?;
            assert_eq!(accepted.imported, 1);
            assert_eq!(accepted.completed, vec![true]);
            let refreshed = app.store.entry_record(&id)?.ok_or_else(||anyhow::anyhow!("refreshed row"))?;
            assert_eq!(refreshed.memory.user,"preserved-library-owner");
            assert_eq!(refreshed.entry.user,"different-payload-author");
            let stored = app.store.all(true)?;
            assert_eq!(
                app.store.entry_record(&stored[0].id)?.unwrap().entry.content,
                "synthetic refreshed source body"
            );
        }
        Ok(())
    }

    #[test]
    fn sqlite_refresh_rechecks_dirty_edit_inside_write_transaction() -> Result<()> {
        let (_isolate, app, mut entries) = fixture(1)?;
        import_entries_with_app(&app, &mut entries, "", |_, _| {}, |_, _| Ok(()), || {})?;
        let id = entries[0].id.clone();
        app.store.clear_dirty(&id)?;
        let mut refresh = entries[0].clone();
        refresh.updated_at = "2099-01-01T00:00:00.000Z".into();
        let mut edit_result = Ok(String::new());
        let outcome = import_entries_with_app(
            &app,
            &mut [refresh],
            "",
            |_, _| {
                edit_result = edit_fixture_body(&app, &id);
            },
            |_, _| Ok(()),
            || {},
        )?;
        edit_result?;
        assert_eq!(outcome.imported, 0);
        assert_eq!(outcome.completed, vec![false]);
        let stored = app.store.all(true)?;
        assert_eq!(
            app.store.entry_record(&stored[0].id)?.unwrap().entry.content,
            "synthetic unsynced user edit"
        );
        Ok(())
    }

    #[test]
    fn store_scoped_deferred_sealing_and_admission_rejection() -> Result<()> {
        let (_isolate, app, mut entries) = fixture(1)?;
        let denied = import_entries_into_store(
            &app.store,
            "fixture-library-owner",
            None::<&crate::core_sdk::search::HashingEmbedder>,
            &mut entries,
            "",
            |_, _| {},
            |_, _| Ok(()),
            || Ok(false),
            || {},
        );
        assert!(denied.is_err());
        assert!(app.store.all(true)?.is_empty());

        let mut any_committed = false;
        let err = import_entries_into_store(
            &app.store,
            "fixture-library-owner",
            None::<&crate::core_sdk::search::HashingEmbedder>,
            &mut entries,
            "",
            |_, _| {},
            |_, _| anyhow::bail!("cursor write failed"),
            || Ok(true),
            || {
                any_committed = true;
            },
        );
        assert!(err.is_err());
        assert!(any_committed);
        assert_eq!(app.store.all(true)?.len(), 1);
        entries[0].id = "invalid-hypothesis".into();
        entries[0].kind = crate::Kind::Hypothesis;
        entries[0].metadata.memory_contract = 0;
        assert!(import_entries_into_store(
            &app.store, "fixture-library-owner", None::<&crate::core_sdk::search::HashingEmbedder>, &mut entries, "",
            |_, _| {}, |_, _| Ok(()), || Ok(true), || panic!("invalid entry committed"),
        ).is_err());
        assert_eq!(app.store.all(true)?.len(), 1);
        Ok(())
    }
}
