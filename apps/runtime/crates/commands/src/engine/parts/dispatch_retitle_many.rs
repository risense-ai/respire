{
            let store = build_local()?;
            let text = std::fs::read_to_string(&file)
                .map_err(|e| anyhow!("failed to read {file}: {e}"))?;
            let items: Vec<serde_json::Value> =
                serde_json::from_str(&text).map_err(|e| anyhow!("failed to parse {file}: {e}"))?;
            let mut all = store.active_entry_records(items.iter().filter_map(|item| item["id"].as_str()))?;
            let by_id: std::collections::HashMap<_, _> = all.iter().enumerate()
                .map(|(index, row)| (row.entry.id.clone(), index)).collect();
            for item in &items {
                let id = item["id"].as_str().unwrap_or_default();
                if let Some(row) = by_id.get(id).map(|index| &all[*index]).filter(|row| !row.memory.deleted) {
                    respire_app::metadata_gate::ensure_write(&store, &row.entry)?;
                }
            }
            let mut done = 0usize;
            let mut missing = 0usize;
            for it in &items {
                let id = it["id"].as_str().unwrap_or_default();
                let title = it["title"].as_str().unwrap_or_default().to_owned();
                if id.is_empty() {
                    continue;
                }
                let Some(captured) = by_id.get(id).map(|index| &mut all[*index]).filter(|row| !row.memory.deleted) else {
                    missing += 1;
                    continue;
                };
                let mut entry = captured.entry.clone();
                entry.title = title;
                entry.updated_at = store.edit_stamp(&entry.id)?;
                entry.modified_by = respire_app::service::device_tag();
                let artifact = respire_app::service::prepare_local_artifact(embedder!(), &entry)?;
                captured.version = store.put_entry(&entry, &captured.memory.user, &entry.updated_at,
                    false, Some(captured.version), &artifact)?;
                captured.entry = entry;
                done += 1;
            }
            let status = if missing == 0 {
                OutputStatus::Ok
            } else {
                OutputStatus::Warn
            };
            if done > 0 { respire_app::service::notify_index(); }
            emit_result(ResultEnvelope::new(
                "retitle-many",
                status,
                serde_json::json!({"updated": done, "missing": missing}),
                vec![
                    OutputItem::new("updated", OutputStatus::Ok, done.to_string()),
                    OutputItem::new(
                        "missing",
                        if missing == 0 {
                            OutputStatus::Ok
                        } else {
                            OutputStatus::Warn
                        },
                        missing.to_string(),
                    ),
                ],
            ))?;
            schedule_autosync();
}
