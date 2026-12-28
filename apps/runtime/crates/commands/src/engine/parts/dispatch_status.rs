{
            let (profile, store) = service::open_store_with_profile()?;
            let user = store.local_owner()?;
            let (local_total, local_alive, max_updated_at) = match respire_app::transport::local::cached_status_snapshot(
                &service::database_path(&profile)?,
            ) {
                Some(snapshot) => (snapshot.local_total, snapshot.local_alive, snapshot.max_updated_at),
                None => store.status_summary()?,
            };
            if json_mode() {
                // Lightweight status (no session unlock, no embedder) - the client calls this often at start; must be fast
                let si = respire_app::service::session_info();
                let remote = remote_configured();
                let mut v = serde_json::json!({
                    "unlocked": true,
                    "offline": !remote,
                    "data_dir": profile.to_string_lossy(),
                    "session": si,
                    "server_addr": respire_app::service::server_addr(),
                    "autosync": respire_app::service::autosync_enabled(),
                    "remote_configured": remote,
                });
                v["local_total"] = serde_json::json!(local_total);
                v["local_alive"] = serde_json::json!(local_alive);
                v["max_updated_at"] = serde_json::json!(max_updated_at);
                v["workspace"] = serde_json::json!(respire_app::service::workspace_mode());
                let live = sync_live();
                v["sync_scheduler"] = crate::rpc_serve::sync_scheduler_status();
                v["recall_statistics"] = rpc::recall_stats_status();
                v["retrieval_index"] = rpc::index_status();
                v["model_operation"] = crate::model_progress::status()?;
                v["sync_live"] = serde_json::json!({
                    "phase": if live.phase.is_empty() { "idle" } else { live.phase.as_str() },
                    "pulled": live.pulled,
                    "pushed": live.pushed,
                    "remote_alive": live.remote_alive,
                    "pending": live.pending,
                    "conflicts": live.conflicts,
                    "error": live.error,
                });
                emit_result(ResultEnvelope::new(
                    "status",
                    OutputStatus::Ok,
                    v,
                    Vec::new(),
                ))?;
                return Ok(());
            }
            let count = local_alive;
            let (mode, server) = match remote_config_from_session_or_env()? {
                Some((addr, _)) => {
                    let mode = if respire_app::service::autosync_enabled() {
                        "cloud sync (auto)"
                    } else {
                        "cloud sync (manual)"
                    };
                    (mode, Some(addr))
                }
                None => ("local authority store (offline)", None),
            };
            let mut items = vec![
                OutputItem::new("mode", OutputStatus::Ok, mode),
                OutputItem::new("user", OutputStatus::Ok, user),
                OutputItem::new("memories", OutputStatus::Ok, count.to_string()),
                OutputItem::new(
                    "local_total",
                    OutputStatus::Ok,
                    local_total.to_string(),
                ),
                OutputItem::new(
                    "max_updated_at",
                    OutputStatus::Ok,
                    max_updated_at.clone().unwrap_or_default(),
                ),
            ];
            if let Some(addr) = server.as_ref() {
                items.insert(2, OutputItem::new("server", OutputStatus::Ok, addr.clone()));
            }
            emit_result(ResultEnvelope::new(
                "status",
                OutputStatus::Ok,
                serde_json::json!({
                    "remote_configured": server.is_some(),
                    "local_alive": count,
                    "local_total": local_total,
                    "retrieval_index": rpc::index_status(),
                    "model_operation": crate::model_progress::status()?,
                    "max_updated_at": max_updated_at,
                }),
                items,
            ))?;
}
