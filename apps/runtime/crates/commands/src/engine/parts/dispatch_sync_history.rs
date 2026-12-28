{
            let local = sync_phase(build_local)?;
            let binding = crate::sync_flow::inspection_binding(&local, remote)?;
            // Offline export needs the selected profile's unlocked keys, not a
            // cloud binding. A locked profile still exposes metadata only.
            let offline_keys = if binding.is_none() && !remote {
                sync_phase(auth::load_local_session).ok()
            } else { None };
            let keys = binding.as_ref().map(|value| &value.keys).or(offline_keys.as_ref());
            let (mut history, next_after) = sync_phase(|| {
                if local_conflicts {
                    local.local_compatibility_history(id.as_deref(), after.as_deref())
                } else {
                    Ok((local.local_history(id.as_deref())?, None))
                }
            })?;
            if let Some(binding) = binding.as_ref().filter(|_| remote) {
                let transport = &binding.remote;
                sync_phase(|| binding.local(|| Ok(())))?;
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
                let Some(keys) = keys else {
                    row["locked"] = serde_json::json!(true);
                    continue;
                };
                match respire_app::sync::history_export::describe(keys, &b) {
                    Ok(serde_json::Value::Object(values)) => {
                        for (key, value) in values { row[key] = value; }
                    },
                    _ => row["decode_error"] = serde_json::json!("version unavailable"),
                }
            }
            let exported = history.iter().filter(|row| row["record"].is_object()).count();
            let complete_export = exported == history.len();
            let status = if local_conflicts && !complete_export { OutputStatus::Warn } else { OutputStatus::Ok };
            let mut result = ResultEnvelope::new(
                "sync-history",
                status,
                serde_json::json!({"count": history.len(), "remote": remote,
                    "local_conflicts":local_conflicts, "next_after":next_after,
                    "complete_export":complete_export,"exported_records":exported}),
                vec![OutputItem::new(
                    "versions",
                    status,
                    history.len().to_string(),
                )],
            );
            result.details = serde_json::Value::Array(history);
            if !result.details.as_array().is_some_and(Vec::is_empty) {
                result.actions.push("sync-history --json".into());
            }
            result.actions.push("sync-history --local-conflicts --json".into());
            emit_result(result)?;
}
