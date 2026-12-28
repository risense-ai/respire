//! Preserve Core's typed metadata failure across native and worker boundaries.
use anyhow::{bail, Result};
use respire_protocol::MetadataError;
use serde_json::Value;

fn from_code(code: Option<&str>) -> Option<MetadataError> {
    match code? {
        "unsupported_metadata" => Some(MetadataError {
            code: "unsupported_metadata",
            message: "Unsupported memory metadata",
        }),
        "invalid_metadata" => Some(MetadataError {
            code: "invalid_metadata",
            message: "Invalid memory metadata",
        }),
        _ => None,
    }
}

pub(crate) fn from_worker_error(frame: &Value) -> Option<MetadataError> {
    if !frame["error"].is_string() || frame.get("result").is_some() {
        return None;
    }
    from_code(frame["metadata_code"].as_str())
}

pub(super) fn failure(response: &Value, code: i32, request_id: &str) -> Result<Value> {
    super::validate_response_identity(response, request_id)?;
    let error = &response["error"];
    anyhow::ensure!(
        error["code"].as_i64() == Some(i64::from(code))
            && error["message"].is_string()
            && response.get("result").is_none(),
        "invalid Core error response"
    );
    let message = format!("Core error {code}: {}", error["message"]);
    // Only the existing ENGINE_FAILURE contract carries algorithm failures.
    // Older Core replies and unrecognized/malformed codes remain generic errors.
    if code == 6 {
        if let Some(metadata) = from_code(error["metadata_code"].as_str()) {
            return Err(anyhow::Error::new(metadata).context(message));
        }
    }
    bail!("{message}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_core_metadata_failure_retains_its_domain_type() -> Result<()> {
        let payload: respire_protocol::PayloadV2 = serde_json::from_value(json!({
            "kind":"context","tags":"","title":"fixture","content":"complete source",
            "user":"author","computer":"","project":"","created_at":"","updated_at":"",
            "memory_contract":1,"artifact":{"path":"fixture","future":{"private":"opaque"}}
        }))?;
        let mut entry = payload
            .into_entry("fixture".into())
            .map_err(anyhow::Error::msg)?;
        let mut core = crate::Core::new()?;
        let error = core
            .call("memory_metadata_validate", json!({"entry":entry}))
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<MetadataError>().unwrap().code,
            "unsupported_metadata"
        );
        entry
            .metadata
            .artifact
            .as_mut()
            .unwrap()
            .unknown_fields
            .clear();
        assert!(
            core.call("memory_metadata_validate", json!({"entry":entry}))?["record_revision"]
                .is_string()
        );
        assert!(!core
            .call("memory_metadata_validate", Value::Null)
            .unwrap_err()
            .is::<MetadataError>());
        Ok(())
    }

    #[test]
    fn metadata_codes_require_an_intact_typed_native_error() -> Result<()> {
        let valid = json!({"schema_version":1,"request_id":"1",
            "error":{"code":6,"message":"private diagnostic","metadata_code":"unsupported_metadata"}});
        let error = failure(&valid, 6, "1").unwrap_err();
        assert_eq!(
            error.downcast_ref::<MetadataError>().unwrap().code,
            "unsupported_metadata"
        );
        for pointer in [
            "/schema_version",
            "/request_id",
            "/error/code",
            "/error/message",
            "/error/metadata_code",
        ] {
            let mut malformed = valid.clone();
            *malformed.pointer_mut(pointer).unwrap() = Value::Null;
            assert!(!failure(&malformed, 6, "1")
                .unwrap_err()
                .is::<MetadataError>());
        }
        let text_only = json!({"schema_version":1,"request_id":"1",
            "error":{"code":6,"message":"unsupported_metadata: private diagnostic"}});
        assert!(!failure(&text_only, 6, "1")
            .unwrap_err()
            .is::<MetadataError>());
        assert!(!failure(&valid, 7, "1").unwrap_err().is::<MetadataError>());
        let mut worker =
            json!({"id":1,"error":"private diagnostic","metadata_code":"unsupported_metadata"});
        assert_eq!(
            from_worker_error(&worker).unwrap().code,
            "unsupported_metadata"
        );
        worker["result"] = Value::Null;
        assert!(from_worker_error(&worker).is_none());
        assert!(
            from_worker_error(&json!({"id":1,"error":"unsupported_metadata: text only"})).is_none()
        );
        Ok(())
    }
}
