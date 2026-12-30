//! Single-transaction trivial daily diary aggregation for HTTP memory creation.
use respire_app::{
    memory::Kind,
    service,
    transport::local::{LocalStore, LocalRecord},
    MemoryEntry,
};

pub(super) struct DiaryPlan {
    pub previous: Option<i64>,
    pub duplicates: Vec<LocalRecord>,
}

pub(super) fn prepare_create_diary(
    store: &LocalStore,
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
            previous: None,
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
        let user = crate::util::current_user();
        let (track_id, track_title) = crate::engine::diary_track_identity(&user, &day);
        let marker = crate::engine::diary_track_marker(&day);
        let rows = store.active_diary_tracks(&track_id, &track_title)?;
        let tracks = crate::engine::select_diary_tracks(&rows, &track_id, &track_title, |memory| {
            if memory.entry.id != track_id && memory.entry.importance != "trivial" {
                return Ok(false);
            }
            let author = memory.entry.user.clone();
            Ok(author == user || author == account)
        })?;
        if !tracks.is_empty() {
            let main = tracks[0];
            let mut merged = format!("{marker}\n");
            for t in &tracks {
                let full = t.entry.clone();
                for row in full.content.lines() {
                    if row.trim() == marker || row.trim().is_empty() {
                        continue;
                    }
                    merged.push_str(row.trim_end());
                    merged.push('\n');
                }
            }
            merged.push_str(&line);
            let mut existing = main.entry.clone();
            existing.content = merged;
            existing.updated_at = store.edit_stamp(&main.entry.id)?;
            existing.modified_by = service::device_tag();
            *entry = existing;
            let duplicates = tracks[1..].iter().map(|row| (*row).clone()).collect();
            return Ok(DiaryPlan {
                previous: Some(main.version),
                duplicates,
            });
        }
        entry.id = track_id;
        entry.title = track_title;
        entry.content = format!("{marker}\n{line}");
        let tombstone = store.entry_record(&entry.id)?.filter(|row| row.memory.deleted);
        if tombstone.is_some() { entry.updated_at = store.edit_stamp(&entry.id)?; }
        return Ok(DiaryPlan {
            previous: tombstone.map(|row| row.version),
            duplicates: Vec::new(),
        });
    }
    Ok(DiaryPlan {
        previous: None,
        duplicates: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use respire_app::transport::MemoryTransport;
    use crate::runtime_http::v1::writes::memory_fields;
    use chrono::TimeZone;
    use respire_app::MemoryEntry;

    fn test_entry(user: &str, title: &str, content: &str, importance: &str) -> MemoryEntry {
        let mut entry = crate::runtime_http::v1::writes::new_entry(
            user.to_owned(),
            title.to_owned(),
            content.to_owned(),
        );
        entry.importance = importance.to_owned();
        entry
    }

    #[test]
    fn diary_rollover_duplicate_merge_and_source_guard() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open_plaintext(&dir.path().join("memories.db"))?;

        let day1 = chrono::Local.with_ymd_and_hms(2026, 12, 17, 23, 55, 0).single().expect("valid day1");
        let day2 = chrono::Local.with_ymd_and_hms(2026, 12, 18, 0, 5, 0).single().expect("valid day2");

        // Seed retitled deterministic track + duplicate legacy dated track for day1 under current_user().
        let user = crate::util::current_user();
        let (track_id, legacy_title) = crate::engine::diary_track_identity(&user, "2026-12-17");
        let mut main_entry = test_entry(&user, "Custom Retitled Track", "first note", "trivial");
        main_entry.id = track_id.clone();
        store.put_entry(&main_entry, &user, &main_entry.updated_at, false, None, &[])?;

        let mut legacy_dup = test_entry(&user, &legacy_title, "legacy note", "trivial");
        legacy_dup.id = "legacy-dup-1".to_owned();
        store.put_entry(&legacy_dup, &user, &legacy_dup.updated_at, false, None, &[])?;
        let legacy_stored = store.entry_record(&legacy_dup.id)?.expect("fixture duplicate");

        let mut important_same_title = test_entry(&user, &legacy_title, "important decision", "important");
        important_same_title.id = "important-same-title".to_owned();
        store.put_entry(&important_same_title, &user, &important_same_title.updated_at, false, None, &[])?;

        // Append at 23:55 on day1 with a different account merges both into main_entry, preserving retitled title, and tombstones legacy_dup.
        let mut append_entry = test_entry("different-account", "", "midnight wrap", "trivial");
        let plan = prepare_create_diary(&store, "different-account", false, false, &mut append_entry, day1)?;
        assert_eq!(append_entry.id, track_id);
        assert_eq!(append_entry.title, "Custom Retitled Track");
        assert_eq!(plan.duplicates.len(), 1);
        assert!(append_entry
            .content
            .starts_with(&crate::engine::diary_track_marker("2026-12-17")));
        assert!(append_entry.content.contains("first note"));
        assert!(append_entry.content.contains("legacy note"));
        assert!(append_entry.content.contains("midnight wrap"));

        store.write_transaction(|| {
            memory_fields::commit_diary(
                &store,
                &append_entry,
                plan.previous,
                &plan.duplicates,
                || true,
            )
        })?;
        assert!(store.active_memory_exact("legacy-dup-1")?.is_none());
        assert!(store.active_memory_exact("important-same-title")?.is_some());
        let saved = store.active_memory_exact(&track_id)?.expect("track").entry;
        assert_eq!(saved.title, "Custom Retitled Track");

        // Midnight rollover to day2 creates a separate track ID.
        let mut day2_entry = test_entry("alice", "", "after midnight", "trivial");
        let plan2 = prepare_create_diary(&store, "alice", false, false, &mut day2_entry, day2)?;
        assert!(plan2.previous.is_none());
        assert_ne!(day2_entry.id, track_id);

        // Stale duplicate version must reject with MemorySourceChanged.
        let mut stale_dup = legacy_stored.clone();
        stale_dup.entry.id = track_id.clone();
        stale_dup.version = 0;
        let mut conflict_entry = test_entry("alice", "Other", "body", "trivial");
        let err = store
            .write_transaction(|| {
                memory_fields::commit_diary(&store, &conflict_entry, None, &[stale_dup], || true)
            })
            .expect_err("stale duplicate must fail");
        assert!(err.downcast_ref::<respire_app::transport::local::MemorySourceChanged>().is_some());
        conflict_entry.id = "noop".to_owned();
        store.forget(&track_id)?;
        let deleted = store.entry_record(&track_id)?.ok_or_else(||anyhow::anyhow!("retained diary tombstone"))?;
        let mut future = deleted.entry;
        future.updated_at = "2099-01-01T00:00:00.000Z".into();
        store.put_entry(&future,&user,&future.updated_at,true,Some(deleted.version),&[])?;
        let deleted = store.entry_record(&track_id)?.ok_or_else(||anyhow::anyhow!("future tombstone"))?;
        assert!(deleted.memory.deleted && deleted.entry.content.contains("first note"));
        let mut recreated = test_entry(&user,"","new isolated segment","trivial");
        let recreation = prepare_create_diary(&store,&user,false,false,&mut recreated,day1)?;
        assert_eq!(recreation.previous,Some(deleted.version));
        assert!(respire_app::transport::compare_timestamps(&recreated.updated_at,&deleted.memory.updated_at)?.is_gt());
        assert!(!recreated.content.contains("first note"));
        let mut restored = deleted.entry.clone();
        restored.content.push_str("\nconcurrent restore");
        store.put_entry(&restored,&user,&store.edit_stamp(&track_id)?,false,Some(deleted.version),&[])?;
        let error = memory_fields::commit_diary(&store,&recreated,recreation.previous,&[],||true)
            .err().ok_or_else(||anyhow::anyhow!("stale recreation overwrote restore"))?;
        assert!(error.downcast_ref::<respire_app::transport::local::MemorySourceChanged>().is_some());
        assert_eq!(store.entry_record(&track_id)?.ok_or_else(||anyhow::anyhow!("concurrent restore retained"))?.entry.content,restored.content);
        Ok(())
    }
}
