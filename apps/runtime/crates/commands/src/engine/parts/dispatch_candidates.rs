{
            let store = selected_store()?;
            let source = respire_app::service::CandidateSource::ready(&store)?;
            let report = source.report(&store, &store.retrieval_model()?, &content)?;
            let mut result = ResultEnvelope::new(
                "candidates",
                OutputStatus::Ok,
                serde_json::json!({
                    "merge_count": report.merge.len(),
                    "parent_count": report.parent.len(),
                    "limit": report.limit,
                    "truncated": report.truncated,
                    "total_candidates": report.total_candidates,
                }),
                vec![
                    OutputItem::new(
                        "merge candidates",
                        OutputStatus::Ok,
                        report.merge.len().to_string(),
                    ),
                    OutputItem::new(
                        "parent candidates",
                        OutputStatus::Ok,
                        report.parent.len().to_string(),
                    ),
                ],
            );
            result.details = serde_json::json!({
                "merge": report.merge,
                "parent": report.parent,
                "limit": report.limit,
                "truncated": report.truncated,
                "total_candidates": report.total_candidates,
            });
            result.actions.push("candidates <content> --json".into());
            result.actions.extend(respire_app::service::write_decision_actions().iter().map(|action| (*action).to_owned()));
            emit_result(result)?;
}
