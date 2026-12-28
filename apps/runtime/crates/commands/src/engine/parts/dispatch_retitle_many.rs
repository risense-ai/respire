{
            let store = selected_store()?;
            let text = std::fs::read_to_string(&file)
                .map_err(|e| anyhow!("failed to read {file}: {e}"))?;
            let items: Vec<serde_json::Value> =
                serde_json::from_str(&text).map_err(|e| anyhow!("failed to parse {file}: {e}"))?;
            let (done, missing) = store.write_transaction(|| {
                let mut done = 0usize;
                let mut missing = 0usize;
                for item in &items {
                    let id = item["id"].as_str().unwrap_or_default();
                    if id.is_empty() { continue; }
                    let found = respire_app::service::local_memory::update(&store, id, |entry| {
                        entry.title = item["title"].as_str().unwrap_or_default().to_owned();
                        entry.modified_by = respire_app::service::device_tag();
                        Ok(())
                    })?;
                    if found.is_some() { done += 1; } else { missing += 1; }
                }
                Ok((done, missing))
            })?;
            let status = if missing == 0 {
                OutputStatus::Ok
            } else {
                OutputStatus::Warn
            };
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
