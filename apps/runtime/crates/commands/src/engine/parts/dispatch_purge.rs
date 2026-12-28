{
            let store = selected_store()?;
            let full = resolve_prefix_incl_deleted(&store, &id)?;
            let purged = store.purge_memory_exact(&full)?;
            report_orphans(&store, "purge");
            let status = if purged {
                OutputStatus::Ok
            } else {
                OutputStatus::Fail
            };
            emit_result(ResultEnvelope::new(
                "purge",
                status,
                serde_json::json!({"purged":purged,"id":full}),
                vec![OutputItem::new(
                    "entry",
                    status,
                    if purged { "purged" } else { "not found" },
                )],
            ))?;
            if purged {
                schedule_autosync();
            }
}
