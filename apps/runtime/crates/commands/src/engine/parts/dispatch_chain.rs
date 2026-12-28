{
            let store = selected_store()?;
            let full = match service::resolve_local_id(&store, &id) {
                Ok(v) => v,
                Err(e) if e.is::<respire_app::input_error::InputError>() => {
                    emit_result(ResultEnvelope::new(
                        "chain",
                        OutputStatus::Fail,
                        serde_json::json!({"id": id, "depth": depth}),
                        vec![OutputItem::new(
                            "entry",
                            OutputStatus::Fail,
                            format!("not found ({e})"),
                        )],
                    ))?;
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            let read = |id: &str| -> Result<_> {
                service::local_memory::read(&store, id)?
                    .ok_or_else(|| respire_app::transport::local::MemorySourceChanged.into())
            };
            let mut ancestors = Vec::new();
            for pid in store.ancestor_chain(&full)? {
                if let Some(entry) = service::local_memory::read(&store, &pid)? {
                    ancestors.push(entry);
                }
            }
            let entry = read(&full)?;
            // Walk the active descendants up to the requested depth.
            let mut descendants: Vec<(usize, respire_app::MemoryEntry)> = Vec::new();
            let mut frontier: Vec<(String, usize)> = vec![(full.clone(), 1)];
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            while let Some((cur, lv)) = frontier.pop() {
                if lv > depth {
                    continue;
                }
                for c in store.children(&cur)? {
                    if !seen.insert(c.id.clone()) {
                        continue;
                    }
                    descendants.push((lv, read(&c.id)?));
                    frontier.push((c.id, lv + 1));
                }
            }
            let anc_json: Vec<serde_json::Value> = ancestors
                .iter()
                .map(|a| serde_json::json!({ "id": a.id, "title": a.title, "content": a.content }))
                .collect();
            let des_json: Vec<serde_json::Value> = descendants
                .iter()
                .map(|(lv, d)| serde_json::json!({ "level": lv, "id": d.id, "title": d.title, "content": d.content }))
                .collect();
            let mut items = Vec::with_capacity(ancestors.len() + descendants.len() + 1);
            for a in &ancestors {
                items.push(OutputItem::new(
                    format!("cause-{}", short_id(&a.id)),
                    OutputStatus::Ok,
                    if a.title.is_empty() { short_id(&a.id) } else { a.title.clone() },
                ));
            }
            items.push(OutputItem::new(
                "entry",
                OutputStatus::Ok,
                format!("{} {}", short_id(&entry.id), entry.title),
            ));
            for (lv, d) in &descendants {
                items.push(OutputItem::new(
                    format!("effect-{lv}-{}", short_id(&d.id)),
                    OutputStatus::Ok,
                    d.title.clone(),
                ));
            }
            let mut result = ResultEnvelope::new(
                "chain",
                OutputStatus::Ok,
                serde_json::json!({"id": full, "depth": depth, "ancestors": ancestors.len(), "descendants": descendants.len()}),
                items,
            );
            result.details =
                serde_json::json!({"entry": entry, "ancestors": anc_json, "descendants": des_json});
            emit_result(result)?;
}
