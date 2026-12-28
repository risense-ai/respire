{
            let local = sync_phase(build_local)?;
            let binding = crate::sync_flow::inspection_binding(&local, remote)?;
            let mut history = sync_phase(|| local.local_history(id.as_deref()))?;
            if let Some(binding) = binding.as_ref().filter(|_| remote) {
                let transport = &binding.remote;
                let cap = transport
                    .capabilities()?
                    .ok_or_else(|| anyhow!("server does not support revision history"))?;
                let changes =
                    read_remote_sync_history(binding, &cap.epoch, id.as_deref(), None, None)?;
                let local_operations: Vec<_> = history
                    .into_iter()
                    .filter(|row| row.get("rev").is_none())
                    .collect();
                history = changes
                    .into_iter()
                    .map(|change| {
                        serde_json::json!({
                            "epoch":cap.epoch, "rev":change.rev, "status":change.status,
                            "op_id":change.op_id, "blob":change.blob
                        })
                    })
                    .collect();
                history.extend(local_operations);
            }
            for row in &mut history {
                let Some(blob) = row.as_object_mut().and_then(|obj| obj.remove("blob")) else {
                    continue;
                };
                let b: respire_app::StoredMemory = serde_json::from_value(blob)?;
                row["id"] = serde_json::json!(b.id);
                row["deleted"] = serde_json::json!(b.deleted);
                let Some(binding) = &binding else {
                    row["locked"] = serde_json::json!(true);
                    continue;
                };
                match MemoryEngine::open(&binding.keys, &b) {
                    Ok(entry) => row["entry"] = serde_json::to_value(entry)?,
                    Err(_) => row["decode_error"] = serde_json::json!("version unavailable"),
                }
            }
            let mut result = ResultEnvelope::new(
                "sync-history",
                OutputStatus::Ok,
                serde_json::json!({"count": history.len(), "remote": remote}),
                vec![OutputItem::new(
                    "versions",
                    OutputStatus::Ok,
                    history.len().to_string(),
                )],
            );
            result.details = serde_json::Value::Array(history);
            if !result.details.as_array().is_some_and(Vec::is_empty) {
                result.actions.push("sync-history --json".into());
            }
            emit_result(result)?;
}
