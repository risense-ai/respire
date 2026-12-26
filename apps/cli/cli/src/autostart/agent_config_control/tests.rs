use super::*;
use serde_json::{json, Value};
use clap::Parser;

#[test]
fn recall_parser_accepts_local_recall_and_rejects_mode_flags() -> Result<()> {
    assert!(crate::cli_def::Cli::try_parse_from(["rsrs", "recall", "needle", "--titles"]).is_ok());
    for mode in ["fast", "quality"] {
        let error = crate::cli_def::Cli::try_parse_from(["rsrs", "recall", "needle", "--mode", mode])
            .err()
            .context("retired mode flag accepted")?;
        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
    }
    Ok(())
}

#[test]
fn retired_recall_settings_are_rejected_before_profile_or_runtime_access() -> Result<()> {
    let request = format!("desktop-{}", uuid::Uuid::new_v4());
    for setting in [
        "recall_mode=quality",
        "recall_fusion={\"fusion\":\"attention\"}",
        "recall_api_base=http://127.0.0.1:1",
        "recall_model=obsolete",
    ] {
        for result in [control_agent_config(setting), control_core_config_rpc(&request, Some(setting))] {
            let error = result.err().context("retired setting accepted")?;
            assert!(error.downcast_ref::<respire_client_host::input_error::InputError>().is_some());
            assert!(error.to_string().contains("local fast scoring and default legacy fusion"));
        }
    }
    Ok(())
}

#[test]
fn legacy_agent_json_starts_with_an_inert_fusion_candidate() -> Result<()> {
    for fusion in [json!({"fusion":"attention"}), json!({"fusion":"legacy"}), json!("obsolete"), Value::Null] {
        let agent = json!({"read_heat":false, "recall_mode":"quality",
            "recall_api_base":"http://127.0.0.1:1", "recall_model":"obsolete",
            "recall_fusion":fusion});
        assert_eq!(core_candidate(&agent)?, json!({"read_heat":false,"recall_fusion":null}));
    }
    assert!(core_candidate(&json!({"read_heat":"invalid"})).is_err());
    Ok(())
}
