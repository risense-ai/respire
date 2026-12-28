    #[test]
    fn interrupted_load_reports_uncertainty_without_replaying_or_claiming_rollback() {
        let load =
            super::unconfirmed_model_load("host_load_selection", anyhow::anyhow!("IPC closed"));
        let message = format!("{load:#}");
        assert!(message.contains("load outcome unconfirmed"));
        assert!(message.contains("settings may already be saved"));
        assert!(message.contains("previous model recovery unconfirmed"));
        assert!(message.contains("request was not replayed"));
        let other = super::unconfirmed_model_load("model_probe", anyhow::anyhow!("IPC closed"));
        assert_eq!(other.to_string(), "IPC closed");
    }
    use super::*;
    #[test]
    fn timestamp_starts_empty_and_updates_only_on_inference() -> Result<()> {
        const CHILD: &str = "RESPIRE_TEST_INFERENCE_TIMESTAMP";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "worker::tests::timestamp_starts_empty_and_updates_only_on_inference", "--nocapture"])
                .env(CHILD, "1").output()?;
            anyhow::ensure!(output.status.success(), "timestamp child: {} {}",
                String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            return Ok(());
        }
        assert_eq!(last_inference_unix(), None);
        let mut core = crate::Core::new()?;
        core.capabilities()?;
        assert_eq!(last_inference_unix(), None);
        core.load_model(json!({
            "model":"timestamp-fixture","backend":"host_transport",
            "provider":"fixture","protocol":"openai_embeddings","execution_timeout_secs":1,
            "embedding":{"model_id":"timestamp-fixture","revision":"1","dimensions":2,
                "max_tokens":4,"pooling":"mean","normalize":true}
        }), &[], &[])?;
        assert_eq!(last_inference_unix(), None);
        let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
        let request = json!({"model":"timestamp-fixture","text":"timestamp"});
        assert!(core.call_with_transport("model_probe", request.clone(),
            &mut |_| Err(anyhow::anyhow!("transport admission refused"))).is_err());
        assert_eq!(last_inference_unix(), None);
        assert!(core.call_with_transport("model_probe", request,
            &mut |_| Ok(json!({"data":[{"index":0,"embedding":[]}]}))).is_err());
        assert_eq!(last_inference_unix(), None);
        let mut calls = 0;
        core.call_with_transport("model_probe", json!({"model":"timestamp-fixture","text":"timestamp"}),
            &mut |_| { calls += 1; Ok(json!({"data":[{"index":0,"embedding":[1.0,0.0]}]})) })?;
        assert_eq!(calls, 1);
        let completed = last_inference_unix().context("inference completion missing")?;
        assert!(completed >= before);
        // Reading while the worker ownership mutex is held cannot lock or start Core.
        let _guard = PROCESS.lock().map_err(|_| anyhow::anyhow!("worker poisoned"))?;
        assert_eq!(last_inference_unix(), Some(completed));
        core.capabilities()?;
        assert_eq!(last_inference_unix(), Some(completed));
        inference_completed(0);
        assert_eq!(last_inference_unix(), Some(completed));
        Ok(())
    }
    #[test]
    fn borrowed_frames_keep_the_existing_wire_contract() -> Result<()> {
        let payload = json!({"nested":[null, {"body":"synthetic unicode fixture", "ids":[1,2,3]}]});
        let request = RequestFrame {
            id: u64::MAX,
            operation: "query",
            payload: &payload,
            index_root: None,
            transport: true,
            selection: None,
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &request)?;
        let decoded = read_frame(&mut bytes.as_slice(), usize::MAX)?.context("missing test frame")?;
        assert_eq!(decoded["id"].as_u64(), Some(u64::MAX));
        assert_eq!(decoded["operation"], "query");
        assert_eq!(decoded["payload"], payload);
        assert!(decoded["index_root"].is_null());
        assert_eq!(decoded["transport"], true);
        for (key, body) in [
            ("result", ResponseBody::Result { result: &payload }),
            ("callback", ResponseBody::Callback { callback: &payload }),
            (
                "callback_result",
                ResponseBody::CallbackResult {
                    callback_result: &payload,
                },
            ),
            (
                "error",
                ResponseBody::Error {
                    error: String::from("synthetic error"),
                    metadata_code: None,
                },
            ),
            (
                "callback_error",
                ResponseBody::CallbackError {
                    callback_error: String::from("synthetic error"),
                },
            ),
        ] {
            bytes.clear();
            write_frame(&mut bytes, &ResponseFrame { id: 9, body })?;
            let decoded = read_frame(&mut bytes.as_slice(), usize::MAX)?.context("missing test frame")?;
            assert_eq!(decoded["id"], 9);
            assert_eq!(decoded.as_object().map(|object| object.len()), Some(2));
            if key.ends_with("error") {
                assert_eq!(decoded[key], "synthetic error");
            } else {
                assert_eq!(decoded[key], payload);
            }
        }
        bytes.clear();
        write_frame(
            &mut bytes,
            &HeartbeatFrame {
                heartbeat: &payload,
            },
        )?;
        let decoded = read_frame(&mut bytes.as_slice(), usize::MAX)?.context("missing test frame")?;
        assert_eq!(decoded["heartbeat"], payload);
        assert!(decoded.get("id").is_none());
        Ok(())
    }

    #[test]
    fn private_frames_preserve_values_and_reject_truncation() {
        let value = json!({"id":9,"result":{"text":"synthetic unicode fixture \u{4e2d}\u{6587}"}});
        let mut bytes = Vec::new();
        assert!(write_frame(&mut bytes, &value).is_ok());
        assert_eq!(read_frame(&mut bytes.as_slice(), usize::MAX).ok().flatten(), Some(value));
        bytes.pop();
        assert!(read_frame(&mut bytes.as_slice(), usize::MAX).is_err());
        assert!(read_frame(&mut [0u8; 8].as_slice(), usize::MAX).is_err());
    }
