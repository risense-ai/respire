#![cfg(test)]

use super::*;

#[test]
#[ignore = "requires RSRS_TEST_RUNTIME_BINARY pointing to a freshly built Runtime"]
fn real_worker_preserves_metadata_error_type_and_stays_healthy() -> Result<()> {
    let binary = std::path::PathBuf::from(std::env::var_os("RSRS_TEST_RUNTIME_BINARY")
        .context("fresh Runtime binary required")?);
    let root = tempfile::tempdir()?;
    struct Cleanup;
    impl Drop for Cleanup { fn drop(&mut self) { let _ = shutdown(); } }
    let _cleanup = Cleanup;
    {
        let mut slot = PROCESS.lock().map_err(|_| anyhow::anyhow!("worker poisoned"))?;
        start_process(&mut slot, None, Some(&binary))?;
    }
    crate::set_index_root(root.path())?;
    let payload: respire_protocol::PayloadV2 = serde_json::from_value(json!({
        "kind":"context","tags":"","title":"fixture","content":"complete source",
        "user":"author","computer":"","project":"","created_at":"","updated_at":"",
        "memory_contract":1,"artifact":{"path":"fixture"}
    }))?;
    let entry = payload.into_entry("fixture".into()).map_err(anyhow::Error::msg)?;
    let known = json!({"entry":entry});
    let mut unknown = known.clone();
    unknown["entry"]["artifact"]["future"] = json!({"private":"opaque"});
    assert!(execute("memory_metadata_validate", &known, None)?["record_revision"].is_string());
    let error = execute("memory_metadata_validate", &unknown, None).unwrap_err();
    assert_eq!(error.downcast_ref::<respire_protocol::MetadataError>().unwrap().code, "unsupported_metadata");
    assert!(execute("memory_metadata_validate", &known, None)?["record_revision"].is_string());
    assert!(!execute("memory_metadata_validate", &Value::Null, None).unwrap_err().is::<respire_protocol::MetadataError>());
    assert!(execute("memory_metadata_validate", &known, None)?["record_revision"].is_string());
    println!("real worker: known revision=true unsupported_metadata=typed malformed=generic healthy_neighbor=true");
    Ok(())
}

#[test]
#[ignore = "requires RSRS_TEST_RUNTIME_BINARY pointing to a freshly built Runtime"]
fn real_worker_inference_updates_host_atomic_without_status_rpc() -> Result<()> {
    const CHILD: &str = "RESPIRE_TEST_BINARY_TIMESTAMP";
    if std::env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir()?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "worker::inference_binary_tests::real_worker_inference_updates_host_atomic_without_status_rpc", "--ignored", "--nocapture"])
            .env(CHILD, "1").env("RSRS_DATA_DIR", root.path())
            .env("HOME", root.path()).env("USERPROFILE", root.path()).output()?;
        anyhow::ensure!(output.status.success(), "binary timestamp child: {} {}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        print!("{}", String::from_utf8_lossy(&output.stdout));
        return Ok(());
    }
    let binary = std::path::PathBuf::from(std::env::var_os("RSRS_TEST_RUNTIME_BINARY").context("Runtime binary required")?);
    let root = tempfile::tempdir()?;
    let literal = concat!(
        "08093a97010a1c0a0566697865641209656d62656464696e6722084964656e74697479120973796e7468657469632a2c0801",
        "08041001420566697865646a1b0a086c6f636174696f6e120f6d6f64656c2e6f6e6e785f6461746170015a210a09696e7075",
        "745f69647312140a120807120e0a0208010a081206746f6b656e73621b0a09656d62656464696e67120e0a0c080112080a0208010a0208044202100d",
    );
    let graph = (0..literal.len()).step_by(2).map(|i| u8::from_str_radix(&literal[i..i+2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let tokenizer = br#"{"version":"1.0","model":{"type":"WordLevel","vocab":{"[UNK]":0},"unk_token":"[UNK]"}}"#;
    let companion = [1.0f32,0.0,0.0,0.0].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>();
    let write = |name: &str, bytes: &[u8]| -> Result<Value> {
        let path = root.path().join(name);
        std::fs::write(&path, bytes)?;
        Ok(json!({"path":path,"sha256":crate::host::digest(bytes),"size":bytes.len()}))
    };
    let selection: crate::profiles::Selection = serde_json::from_value(json!({
        "model":"fixture-external","backend":"onnx","engine":"cpu","variant":"fp32",
        "profile":{"id":"fixture-external","embedding":{"model_id":"fixture-external","revision":"r1",
            "dimensions":4,"max_tokens":32,"pooling":"sentence_embedding","normalize":true,"query_prefix":"","document_prefix":""},
            "onnx":{"input_ids":"input_ids","output":"embedding"},
            "weights":write("model.onnx", &graph)?, "tokenizer":write("tokenizer.json",tokenizer)?,
            "companions":[write("model.onnx_data",&companion)?]},
        "backend_profile":{"id":"onnx","backend":"onnx"}
    }))?;
    struct Cleanup;
    impl Drop for Cleanup { fn drop(&mut self) { let _ = shutdown(); } }
    let _cleanup = Cleanup;
    assert_eq!(last_inference_unix(), None);
    {
        let mut slot = PROCESS.lock().map_err(|_| anyhow::anyhow!("worker poisoned"))?;
        start_process(&mut slot, None, Some(&binary))?;
    }
    crate::set_index_root(root.path())?;
    crate::profiles::scoped(selection, || {
        let result = execute("model_probe", &json!({"model":"fixture-external","text":"actual worker inference"}), None)?;
        assert_eq!(result["dimensions"], 4);
        assert_eq!(result["ready"], true);
        let completed = last_inference_unix().context("worker completion did not reach host atomic")?;
        let submitted = NEXT.load(Ordering::Relaxed);
        for _ in 0..100 {
            assert_eq!(last_inference_unix(), Some(completed));
            assert_eq!(status()?["worker_pid"].as_u64().is_some(), true);
        }
        assert_eq!(NEXT.load(Ordering::Relaxed), submitted);
        println!("real worker: dimensions=4 ready=true timestamp_present=true status_reads=100 core_submissions_delta=0");
        Ok(())
    })
}
