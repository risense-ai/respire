{
            let store = selected_store()?;
            // Same resolve_prefix as attach (fixed 2026-09-21): --parent used to be exact-equal,
            // so a short prefix/catalog title always said "target cause missing", unlike attach.
            let id_full = respire_app::service::resolve_local_id(&store, &id)?;
            let parent_full = respire_app::service::resolve_local_id(&store, &parent)?;
            respire_app::service::reparent(&store, &id_full, &parent_full)?;
            // Adoption: a demote-attach is adoption
            let _ = store.mark_adopted(&parent_full);
            let _ = store.mark_adopted(&id_full);
            emit_result(ResultEnvelope::new(
                "demote",
                OutputStatus::Ok,
                serde_json::json!({"id": id_full, "parent": parent_full}),
                vec![
                    OutputItem::new("entry", OutputStatus::Ok, short_id(&id_full)),
                    OutputItem::new("parent", OutputStatus::Ok, short_id(&parent_full)),
                ],
            ))?;
            schedule_autosync();
}
