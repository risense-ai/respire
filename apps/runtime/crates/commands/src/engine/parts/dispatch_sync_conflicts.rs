{
            let local = sync_phase(build_local)?;
            let binding = crate::sync_flow::inspection_binding(&local, refresh)?;
            if let Some(binding) = &binding {
                if refresh {
                    sync_tracked(binding)?;
                } else {
                    let mut after = 0;
                    while let Some(next) =
                        sync_phase(|| local.classify_conflicts_batch(&binding.keys, false, after))?
                    {
                        after = next;
                    }
                }
            }
            let keys = binding.as_ref().map(|binding| &binding.keys);
            let conflicts = sync_phase(|| local.list_conflicts(keys, id.as_deref(), all))?;
            let status = if conflicts.is_empty() {
                OutputStatus::Ok
            } else {
                OutputStatus::Warn
            };
            let mut result = ResultEnvelope::new(
                "sync-conflicts",
                status,
                serde_json::json!({"count": conflicts.len(), "refresh": refresh}),
                vec![OutputItem::new(
                    "conflicts",
                    status,
                    conflicts.len().to_string(),
                )],
            );
            if !conflicts.is_empty() {
                result.actions.push("sync-conflicts --json".into());
                result.actions.push("sync-history --local-conflicts --json".into());
            }
            result.details = serde_json::Value::Array(conflicts);
            emit_result(result)?;
}
