{
            // M5: omitting --title used to silently blank the title (data damage). Now required.
            let Some(new_title) = title.as_ref().filter(|t| !t.trim().is_empty()) else {
                anyhow::bail!("need --title <new-title> (omitting it would blank the title, so there is no empty default)");
            };
            let store = build_local()?;
            // M4: use the shared prefix resolver (used to be exact match; 8-char short id said "not found").
            let captured = respire_app::service::resolve_local_record(&store, id.as_str())?;
            let mut entry = captured.entry.clone();
            respire_app::metadata_gate::ensure_write(&store, &entry)?;
            let old = entry.title.clone();
            entry.title = new_title.clone();
            // Bump updated_at (LWW needs a new timestamp so a remote old blob cannot push back)
            entry.updated_at = store.edit_stamp(&entry.id)?;
            entry.modified_by = respire_app::service::device_tag();
            let artifact = respire_app::service::prepare_local_artifact(embedder!(), &entry)?;
            store.put_entry(&entry, &captured.memory.user, &entry.updated_at, false,
                Some(captured.version), &artifact)?;
            // Adoption: a retitle is adoption
            let _ = store.mark_adopted(&entry.id);
            respire_app::service::notify_index();
            let mut result = ResultEnvelope::new(
                "retitle",
                OutputStatus::Ok,
                serde_json::json!({"id": entry.id, "old_title": old, "new_title": new_title}),
                vec![OutputItem::new(
                    "entry",
                    OutputStatus::Ok,
                    short_id(&entry.id),
                )],
            );
            result.details = serde_json::json!({"entry": entry});
            emit_result(result)?;
            schedule_autosync();
}
