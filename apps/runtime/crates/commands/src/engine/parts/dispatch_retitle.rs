{
            // M5: omitting --title used to silently blank the title (data damage). Now required.
            let Some(new_title) = title.as_ref().filter(|t| !t.trim().is_empty()) else {
                anyhow::bail!("need --title <new-title> (omitting it would blank the title, so there is no empty default)");
            };
            let store = selected_store()?;
            // M4: use the shared prefix resolver (used to be exact match; 8-char short id said "not found").
            let full = respire_app::service::resolve_local_id(&store, id.as_str())?;
            let mut old = String::new();
            let Some(entry) = respire_app::service::local_memory::update(&store, &full, |entry| {
                old = std::mem::replace(&mut entry.title, new_title.clone());
                entry.modified_by = respire_app::service::device_tag();
                Ok(())
            })? else {
                emit_result(ResultEnvelope::new(
                    "retitle",
                    OutputStatus::Fail,
                    serde_json::json!({"id": id}),
                    vec![OutputItem::new("entry", OutputStatus::Fail, "not found")],
                ))?;
                return Ok(());
            };
            // Adoption: a retitle is adoption
            let _ = store.mark_adopted(&entry.id);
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
