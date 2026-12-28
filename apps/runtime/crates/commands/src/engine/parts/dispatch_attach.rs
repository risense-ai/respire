{
            let store = selected_store()?;
            // Always resolve_prefix: exact id -> exact catalog title -> 8-char prefix (char-safe)
            let child = respire_app::service::resolve_local_id(&store, &id)?;
            let parent_full = respire_app::service::resolve_local_id(&store, &parent)?;
            respire_app::service::reparent(&store, &child, &parent_full)?;
            // Adoption: explicit attach is adoption (parent and child both count - choosing the hang and the attached entry are recall decisions)
            let _ = store.mark_adopted(&parent_full);
            let _ = store.mark_adopted(&child);
            emit_result(ResultEnvelope::new(
                "attach",
                OutputStatus::Ok,
                serde_json::json!({"child":child,"parent":parent_full}),
                vec![
                    OutputItem::new(
                        "child",
                        OutputStatus::Ok,
                        respire_app::service::short_id(&child),
                    ),
                    OutputItem::new(
                        "parent",
                        OutputStatus::Ok,
                        respire_app::service::short_id(&parent_full),
                    ),
                ],
            ))?;
            schedule_autosync();
}
