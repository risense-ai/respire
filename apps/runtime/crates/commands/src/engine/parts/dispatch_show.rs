{
            let store = selected_store()?;
            let hits = store.matching_active_ids(id.trim_start_matches('#'))?;
            match hits.as_slice() {
                [full_id] => {
                    let e = respire_app::service::local_memory::read(&store, full_id)?
                        .ok_or_else(|| anyhow::anyhow!("memory changed during show"))?;
                    let s = store.active_memory_exact(full_id)?
                        .ok_or_else(|| anyhow::anyhow!("memory changed during show"))?;
                    let title_of = |pid: &str| -> anyhow::Result<String> {
                        Ok(store.active_memory_exact(pid)?.map(|row| row.local_title)
                            .filter(|title| !title.is_empty()).unwrap_or_else(|| short_id(pid)))
                    };
                    let ancestors: Vec<serde_json::Value> = store
                        .ancestor_chain(&e.id)
                        ?
                        .iter()
                        .map(|pid| Ok(serde_json::json!({"id":pid,"title":title_of(pid)?})))
                        .collect::<anyhow::Result<_>>()?;
                    let children: Vec<serde_json::Value> = store.children(&e.id)?.iter().map(|c| serde_json::json!({"id":c.id,"title":if c.local_title.is_empty(){c.id.chars().take(8).collect::<String>()}else{c.local_title.clone()},"summary":c.local_content_head.chars().take(80).collect::<String>()})).collect();
                    let mut result = ResultEnvelope::new(
                        "show",
                        OutputStatus::Ok,
                        serde_json::json!({"id":e.id,"title":e.title}),
                        vec![OutputItem::new("entry", OutputStatus::Ok, short_id(&e.id))],
                    );
                    result.details = serde_json::json!({"entry":e,"ancestors":ancestors,"children":children,
                        "recall_count": s.local_recall_count});
                    emit_result(result)?;
                }
                _ => emit_result(ResultEnvelope::new(
                    "show",
                    OutputStatus::Fail,
                    serde_json::json!({"id":id}),
                    vec![OutputItem::new("entry", OutputStatus::Fail, "not found")],
                ))?,
            }
}
