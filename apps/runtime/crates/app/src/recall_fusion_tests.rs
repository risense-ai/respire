use super::*;

#[test]
fn historical_agent_recall_configuration_is_ignored_without_rewriting() -> Result<()> {
    let isolated = crate::test_lock::Isolate::new()?;
    let path = crate::service::agent_config_path();
    assert!(path.starts_with(isolated.path()));
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    for fusion in [json!({"fusion":"attention"}), json!({"fusion":"legacy"}),
        json!({"fusion":"unknown","fusion_alpha":9}), json!("obsolete"), Value::Null] {
        let bytes = serde_json::to_vec(&json!({"recall_mode":"quality",
            "recall_api_base":"http://127.0.0.1:1",
            "recall_model":"obsolete","recall_fusion":fusion}))?;
        std::fs::write(&path, &bytes)?;
        assert_eq!(configured()?, json!({}));
        let settings = query_settings()?;
        for (key, value) in defaults() { assert_eq!(settings.get(&key), Some(&value)); }
        let result: Value = crate::core_sdk::execute("query_business", json!({
            "model":"m3", "lexical_only":true, "snapshots":[],
            "query":{"text":"legacy recall fixture","limit":1},
            "mode":"quality", "query_settings":settings, "provider":null,
        }))?;
        assert_eq!(result["mode"], "fast");
        assert_eq!(result["warning"], Value::Null);
        assert_eq!(result["items"], json!([]));
        assert_eq!(std::fs::read(&path)?, bytes);
        let historical = effective(&fusion)?;
        for (key, value) in defaults() { assert_eq!(historical.get(&key), Some(&value)); }
    }
    std::fs::write(&path, b"{")?;
    assert!(configured().is_err());
    Ok(())
}
