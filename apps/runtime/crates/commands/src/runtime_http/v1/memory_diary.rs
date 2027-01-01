//! Single-transaction trivial daily diary aggregation for HTTP memory creation.
use respire_app::{
    memory::Kind,
    service,
    transport::local::LocalStore,
    MemoryEngine, MemoryEntry, SessionKeys, StoredMemory,
};

pub(super) struct DiaryPlan {
    pub previous: Option<String>,
    pub duplicates: Vec<StoredMemory>,
}

pub(super) fn prepare_create_diary(
    store: &LocalStore,
    keys: &SessionKeys,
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
            if memory.id != track_id && memory.local_importance != "trivial" {
                return Ok(false);
            }
            let author = MemoryEngine::open(keys, memory)?.user;
            Ok(author == user || author == account)
        })?;
        if !tracks.is_empty() {
            let main = tracks[0];
            let mut merged = format!("{marker}\n");
            for t in &tracks {
                let full = MemoryEngine::open(keys, t)?;
                for row in full.content.lines() {
                    if row.trim() == marker || row.trim().is_empty() {
                        continue;
                    }
                    merged.push_str(row.trim_end());
                    merged.push('\n');
                }
            }
            merged.push_str(&line);
            let mut existing = MemoryEngine::open(keys, main)?;
            existing.content = merged;
            existing.updated_at = store.edit_stamp(&main.id)?;
            existing.modified_by = service::device_tag();
            *entry = existing;
            let duplicates = tracks[1..].iter().map(|row| (*row).clone()).collect();
            return Ok(DiaryPlan {
                previous: Some(main.source_token().to_owned()),
                duplicates,
            });
        }
        entry.id = track_id;
        entry.title = track_title;
        entry.content = format!("{marker}\n{line}");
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
    use respire_app::{memory::bge::BgeEmbedder, MemoryEntry};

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
        let store = LocalStore::open(&dir.path().join("memories.db"))?;
        let keys = SessionKeys::from_urk([0x5a; 32])?;
        let embedder = BgeEmbedder::load_model("test-hash:8")?;

        let day1 = chrono::Local.with_ymd_and_hms(2026, 12, 17, 23, 55, 0).single().expect("valid day1");
        let day2 = chrono::Local.with_ymd_and_hms(2026, 12, 18, 0, 5, 0).single().expect("valid day2");

        // Seed retitled deterministic track + duplicate legacy dated track for day1 under current_user().
        let user = crate::util::current_user();
        let (track_id, legacy_title) = crate::engine::diary_track_identity(&user, "2026-12-17");
        let mut main_entry = test_entry(&user, "Custom Retitled Track", "first note", "trivial");
        main_entry.id = track_id.clone();
        let main_stored = MemoryEngine::seal(&keys, &embedder, &main_entry, &user)?;
        assert!(store.put(&main_stored)?);

        let mut legacy_dup = test_entry(&user, &legacy_title, "legacy note", "trivial");
        legacy_dup.id = "legacy-dup-1".to_owned();
        let legacy_stored = MemoryEngine::seal(&keys, &embedder, &legacy_dup, &user)?;
        assert!(store.put(&legacy_stored)?);

        let mut important_same_title = test_entry(&user, &legacy_title, "important decision", "important");
        important_same_title.id = "important-same-title".to_owned();
        assert!(store.put(&MemoryEngine::seal(&keys, &embedder, &important_same_title, &user)?)?);

        // Append at 23:55 on day1 with a different account merges both into main_entry, preserving retitled title, and tombstones legacy_dup.
        let mut append_entry = test_entry("different-account", "", "midnight wrap", "trivial");
        let plan = prepare_create_diary(&store, &keys, "different-account", false, false, &mut append_entry, day1)?;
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
                &keys,
                &store,
                &append_entry,
                plan.previous.as_deref(),
                &plan.duplicates,
                || true,
            )
        })?;
        assert!(store.active_memory_exact("legacy-dup-1")?.is_none());
        assert!(store.active_memory_exact("important-same-title")?.is_some());
        let saved = MemoryEngine::open(&keys, &store.active_memory_exact(&track_id)?.expect("track"))?;
        assert_eq!(saved.title, "Custom Retitled Track");

        // Midnight rollover to day2 creates a separate track ID.
        let mut day2_entry = test_entry("alice", "", "after midnight", "trivial");
        let plan2 = prepare_create_diary(&store, &keys, "alice", false, false, &mut day2_entry, day2)?;
        assert!(plan2.previous.is_none());
        assert_ne!(day2_entry.id, track_id);

        // Stale duplicate ciphertext must reject with MemorySourceChanged.
        let mut stale_dup = legacy_stored.clone();
        stale_dup.id = track_id.clone();
        stale_dup.ciphertext = "stale-ciphertext".to_owned();
        stale_dup.local_plain.source_token = "stale-ciphertext".to_owned();
        let mut conflict_entry = test_entry("alice", "Other", "body", "trivial");
        let err = store
            .write_transaction(|| {
                memory_fields::commit_diary(&keys, &store, &conflict_entry, None, &[stale_dup], || true)
            })
            .expect_err("stale duplicate must fail");
        assert!(err.downcast_ref::<respire_app::transport::local::MemorySourceChanged>().is_some());
        conflict_entry.id = "noop".to_owned();
        Ok(())
    }
}
