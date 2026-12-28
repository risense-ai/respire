//! Shared command and HTTP preparation for structured memory writes.
use respire_app::{
    memory::Kind,
    service::{self, local_memory},
    transport::local::{LocalStore, MemorySourceChanged},
    MemoryEntry, StoredMemory,
};

pub(crate) struct DiaryPlan {
    pub previous: bool,
    pub duplicates: Vec<String>,
}

pub(crate) fn prepare_create_diary(
    store: &LocalStore,
    account: &str,
    explicit_title: bool,
    has_metadata_patch: bool,
    entry: &mut MemoryEntry,
    now_local: chrono::DateTime<chrono::Local>,
) -> anyhow::Result<DiaryPlan> {
    prepare_diary_for_user(
        store,
        &crate::util::current_user(),
        account,
        explicit_title,
        has_metadata_patch,
        entry,
        now_local,
    )
}

pub(crate) fn prepare_diary_for_user(
    store: &LocalStore,
    user: &str,
    account: &str,
    explicit_title: bool,
    has_metadata_patch: bool,
    entry: &mut MemoryEntry,
    now_local: chrono::DateTime<chrono::Local>,
) -> anyhow::Result<DiaryPlan> {
    let new_kind = matches!(
        entry.kind,
        Kind::Hypothesis | Kind::Reflection | Kind::SelfNote
    );
    if entry.importance != "trivial" || has_metadata_patch || new_kind {
        return Ok(DiaryPlan {
            previous: false,
            duplicates: Vec::new(),
        });
    }
    if service::diary_mode() != "verbose" && !explicit_title {
        let day = now_local.format("%Y-%m-%d").to_string();
        let line = format!(
            "\u{3010}{}\u{3011}{}",
            now_local.format("%H:%M"),
            entry.content.trim()
        );
        let (track_id, track_title) = crate::engine::diary_track_identity(user, &day);
        let marker = crate::engine::diary_track_marker(&day);
        let mut rows = store.active_diary_tracks(&track_id, &track_title)?;
        rows.retain(|row| row.id == track_id || row.local_importance == "trivial");
        let mut tracks =
            read_tracks(store, &rows, &track_id, &track_title, user, account)?.into_iter();
        if let Some(mut existing) = tracks.next() {
            let mut merged = format!("{marker}\n");
            for full in std::iter::once(&existing).chain(tracks.as_slice()) {
                for row in full.content.lines() {
                    if row.trim() == marker || row.trim().is_empty() {
                        continue;
                    }
                    merged.push_str(row.trim_end());
                    merged.push('\n');
                }
            }
            merged.push_str(&line);
            existing.content = merged;
            existing.updated_at = store.edit_stamp(&existing.id)?;
            existing.modified_by = service::device_tag();
            *entry = existing;
            let duplicates = tracks.map(|track| track.id).collect();
            return Ok(DiaryPlan {
                previous: true,
                duplicates,
            });
        }
        entry.id = track_id;
        entry.title = track_title;
        entry.content = format!("{marker}\n{line}");
    }
    Ok(DiaryPlan {
        previous: false,
        duplicates: Vec::new(),
    })
}

// Keep the bodies used for author checks in the engine's merge order.
pub(crate) fn read_tracks(
    store: &LocalStore,
    rows: &[StoredMemory],
    id: &str,
    title: &str,
    user: &str,
    account: &str,
) -> anyhow::Result<Vec<MemoryEntry>> {
    let mut entries = std::collections::HashMap::new();
    let tracks = crate::engine::select_diary_tracks(rows, id, title, |row| {
        let entry = local_memory::read(store, &row.id)?.ok_or(MemorySourceChanged)?;
        if entry.user != user && entry.user != account {
            return Ok(false);
        }
        entries.insert(row.id.clone(), entry);
        Ok(true)
    })?;
    tracks
        .into_iter()
        .map(|row| {
            entries
                .remove(&row.id)
                .ok_or_else(|| MemorySourceChanged.into())
        })
        .collect()
}

/// The caller holds the write transaction. Check the snapshot before any reverse edge changes.
pub(crate) fn commit(
    store: &LocalStore,
    entry: &MemoryEntry,
    previous: bool,
    duplicates: &[String],
    revision: &str,
    admit: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(store.memory_revision()? == revision, MemorySourceChanged);
    let current = if previous {
        let record = store
            .read_record(&entry.id)?
            .filter(|row| !row.deleted)
            .ok_or(MemorySourceChanged)?;
        Some(local_memory::EditOrigin::open(record)?)
    } else {
        anyhow::ensure!(
            store.updated_at_of(&entry.id)?.is_none(),
            MemorySourceChanged
        );
        None
    };
    respire_app::metadata_gate::ensure_write(store, entry)?;
    respire_app::metadata_gate::ensure_sources(store, entry)?;
    respire_app::service::update_relations(store, entry, current.as_ref().map(|(old, _)| old))?;
    let record = match current {
        Some((_, origin)) => origin.apply(entry),
        None => respire_app::memory::model::LocalRecord::from_entry(entry, &entry.user),
    };
    anyhow::ensure!(admit(), "memory commit was not admitted");
    let ids: Vec<_> = duplicates.iter().map(String::as_str).collect();
    store.put_diary_record_checked(&record, &store.memory_revision()?, &ids)
}
