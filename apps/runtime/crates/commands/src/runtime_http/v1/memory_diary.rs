#[cfg(test)]
mod tests {
    use crate::engine::memory_write::prepare_create_diary;
    use crate::runtime_http::v1::writes::memory_fields;
    use chrono::TimeZone;
    use respire_app::{service::local_memory, transport::local::MemorySourceChanged};
    use respire_app::{transport::local::LocalStore, MemoryEntry};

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
        let path = dir.path().join("memories.db");
        let store = crate::test_store::create(&path, &crate::util::current_user())?;
        let day1 = chrono::Local
            .with_ymd_and_hms(2026, 12, 17, 23, 55, 0)
            .single()
            .expect("valid day1");
        let day2 = chrono::Local
            .with_ymd_and_hms(2026, 12, 18, 0, 5, 0)
            .single()
            .expect("valid day2");

        // Seed retitled deterministic track + duplicate legacy dated track for day1 under current_user().
        let user = crate::util::current_user();
        let (track_id, legacy_title) = crate::engine::diary_track_identity(&user, "2026-12-17");
        let mut main_entry = test_entry(&user, "Custom Retitled Track", "first note", "trivial");
        main_entry.id = track_id.clone();
        local_memory::create(&store, &main_entry, || true)?;

        let mut legacy_dup = test_entry(&user, &legacy_title, "legacy note", "trivial");
        legacy_dup.id = "legacy-dup-1".to_owned();
        local_memory::create(&store, &legacy_dup, || true)?;

        let mut important_same_title =
            test_entry(&user, &legacy_title, "important decision", "important");
        important_same_title.id = "important-same-title".to_owned();
        local_memory::create(&store, &important_same_title, || true)?;

        let prepare = || -> anyhow::Result<_> {
            let revision = store.memory_revision()?;
            let mut entry = test_entry("different-account", "", "midnight wrap", "trivial");
            let plan =
                prepare_create_diary(&store, "different-account", false, false, &mut entry, day1)?;
            assert!(plan.previous);
            assert_eq!(plan.duplicates, ["legacy-dup-1"]);
            assert_eq!(entry.id, track_id);
            Ok((entry, plan, revision))
        };
        let (entry, plan, revision) = prepare()?;
        local_memory::update(&store, &legacy_dup.id, |duplicate| {
            duplicate.content = "edited legacy note".into();
            Ok(())
        })?
        .expect("duplicate");
        let err = store
            .write_transaction(|| {
                memory_fields::commit(
                    &store,
                    &entry,
                    plan.previous,
                    &plan.duplicates,
                    &revision,
                    || true,
                )
            })
            .expect_err("stale duplicate must fail");
        assert!(err.downcast_ref::<MemorySourceChanged>().is_some());
        assert_eq!(
            local_memory::read(&store, &track_id)?
                .expect("track")
                .content,
            "first note"
        );

        let (entry, plan, revision) = prepare()?;
        store.write_transaction(|| {
            memory_fields::commit(
                &store,
                &entry,
                plan.previous,
                &plan.duplicates,
                &revision,
                || true,
            )
        })?;
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert!(local_memory::read(&store, &legacy_dup.id)?.is_none());
        assert!(local_memory::read(&store, &important_same_title.id)?.is_some());
        let saved = local_memory::read(&store, &track_id)?.expect("track");
        assert_eq!(saved.title, "Custom Retitled Track");
        assert_eq!(
            saved.content,
            format!(
                "{}\nfirst note\nedited legacy note\n\u{3010}23:55\u{3011}midnight wrap",
                crate::engine::diary_track_marker("2026-12-17")
            )
        );

        let revision = store.memory_revision()?;
        let mut entry = test_entry("alice", "", "after midnight", "trivial");
        let plan = prepare_create_diary(&store, "alice", false, false, &mut entry, day2)?;
        assert!(!plan.previous);
        assert!(plan.duplicates.is_empty());
        assert_ne!(entry.id, track_id);
        store.write_transaction(|| {
            memory_fields::commit(
                &store,
                &entry,
                plan.previous,
                &plan.duplicates,
                &revision,
                || true,
            )
        })?;
        assert_eq!(
            local_memory::read(&store, &entry.id)?
                .expect("new day")
                .content,
            entry.content
        );
        Ok(())
    }
}
