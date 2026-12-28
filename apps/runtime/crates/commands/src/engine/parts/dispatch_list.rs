{
            let (profile, store) = service::open_store_with_profile()?;
            store.local_owner()?;
            let (_, mut candidates, _) = store.resident_delta(None, &store.active_generation_key()?)?;
            let mut filter_summary = serde_json::Value::Null;
            // Time filter (§3.8 tidy intake): --since-resort reads resort_at, --since takes an explicit time;
            // both together take the later (stricter). Old entries with empty created_at are excluded.
            if since_resort || since.is_some() {
                let from = list_since_bound(since.as_deref(), since_resort)?;
                let before = candidates.len();
                candidates.retain(|(s, _)| s.local_created_at.as_str() > from.as_str());
                filter_summary =
                    serde_json::json!({"from": from, "before": before, "after": candidates.len()});
            }
            candidates.sort_by(|(a, _), (b, _)| b.updated_at.cmp(&a.updated_at));
            candidates.truncate(limit);
            let items = candidates
                .iter()
                .map(|(_, e)| OutputItem::new(short_id(&e.id), OutputStatus::Ok, e.title.clone()))
                .collect();
            let mut result = ResultEnvelope::new(
                "list",
                OutputStatus::Ok,
                serde_json::json!({"count":candidates.len(),"limit":limit,"filter":filter_summary,"profile":profile.to_string_lossy()}),
                items,
            );
            result.details = serde_json::Value::Array(
                candidates.into_iter()
                    .map(|(stored, e)| {
                        let mut row = serde_json::to_value(e)?;
                        if let Some(obj) = row.as_object_mut() {
                            if metadata {obj.remove("content");}
                            obj.insert("recall_count".into(), serde_json::json!(stored.local_recall_count));
                        }
                        Ok(row)
                    })
                    .collect::<Result<Vec<_>>>()?,
            );
            emit_result(result)?;
}
