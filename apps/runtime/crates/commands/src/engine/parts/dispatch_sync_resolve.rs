{
            let local = sync_phase(build_local)?;
            if epoch.starts_with("local:compatibility:") {
                anyhow::ensure!(head_rev == 0 && action == "keep-current" && content.is_none(),
                    "local conflicts support keep-current with --head-rev 0; use sync-restore for a supported original");
                sync_phase(|| local.keep_local_compatibility_current(&epoch, rev))?;
                let (_, conflicts, _) = sync_phase(|| local.sync_counts())?;
                return emit_result(ResultEnvelope::new(
                    "sync-resolve", OutputStatus::Ok,
                    serde_json::json!({"epoch":epoch,"rev":rev,"processed":true,
                        "action":"keep_current","pending_conflicts":conflicts,"local":true}),
                    vec![OutputItem::new("revision", OutputStatus::Ok, rev.to_string())],
                ));
            }
            let binding = sync_phase(|| BoundSync::open(&local))?;
            sync_tracked(&binding)?;
            sync_phase(|| binding.local(|| {
                local.queue_conflict_resolution(
                    &binding.keys,
                    &epoch,
                    rev,
                    head_rev,
                    &action.replace('-', "_"),
                    content.as_deref(),
                )
            }))?;
            let stats = sync_tracked(&binding)?;
            let processed = sync_phase(|| binding.local(|| local.processed_conflict_action(&epoch, rev)))?;
            emit_result(ResultEnvelope::new(
                "sync-resolve",
                if processed.is_some() {
                    OutputStatus::Ok
                } else {
                    OutputStatus::Pending
                },
                serde_json::json!({"epoch":epoch,"rev":rev,"processed":processed.is_some(),"action":processed,"pending_conflicts":stats.conflicts}),
                vec![OutputItem::new(
                    "revision",
                    if processed.is_some() {
                        OutputStatus::Ok
                    } else {
                        OutputStatus::Pending
                    },
                    rev.to_string(),
                )],
            ))?;
            if processed.is_none() {
                anyhow::bail!("current version changed or the adopt conflicted; the record is still pending - re-run sync-conflicts");
            }
}
