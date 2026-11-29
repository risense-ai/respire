use respire_app::core_sdk::{Core, Prepared};
use std::path::Path;

pub(super) struct ModelJobRoot(tempfile::TempDir);

impl ModelJobRoot {
    pub(super) fn create(base: &Path) -> std::io::Result<Self> {
        let root = tempfile::Builder::new().prefix("candidate-fixture-").tempdir_in(base)?;
        std::fs::create_dir(root.path().join("index"))?;
        std::fs::create_dir(root.path().join("scratch"))?;
        Ok(Self(root))
    }

    pub(super) fn reclaim_stale_slots(_: &Path) -> std::io::Result<usize> {
        Ok(0)
    }

    pub(super) fn root(&self) -> std::io::Result<&Path> {
        Ok(self.0.path())
    }

    pub(super) fn index_root(&self) -> std::io::Result<std::path::PathBuf> {
        Ok(self.0.path().join("index"))
    }

    pub(super) fn scratch_root(&self) -> std::io::Result<std::path::PathBuf> {
        Ok(self.0.path().join("scratch"))
    }

    pub(super) fn remove_empty(self) -> std::io::Result<()> {
        let path = self.0.keep();
        std::fs::remove_dir(path.join("scratch"))?;
        std::fs::remove_dir(path.join("index"))?;
        std::fs::remove_dir(path)
    }
}

pub(super) struct CandidateWorker {
    core: Core,
    target: Selection,
}

impl CandidateWorker {
    pub(super) fn ensure_retired() -> Result<()> {
        Ok(())
    }

    pub(super) fn start(_: &Path, _: &Path, _: &Path, target: Selection) -> Result<Self> {
        target.verify()?;
        let mut core = Core::new()?;
        let weights = target
            .profile
            .weights
            .as_ref()
            .context("fixture weights missing")?;
        let tokenizer = target
            .profile
            .tokenizer
            .as_ref()
            .context("fixture tokenizer missing")?;
        core.load_model(
            target.config()?,
            &std::fs::read(&weights.path)?,
            &std::fs::read(&tokenizer.path)?,
        )?;
        Ok(Self { core, target })
    }

    pub(super) fn probe(&mut self, check: impl Fn() -> Result<()>) -> Result<Value> {
        check()?;
        self.core.call(
            "model_probe",
            json!({"model":self.target.model,"text":"Respire candidate fixture"}),
        )
    }

    pub(super) fn prepare(
        &mut self,
        entry: &MemoryEntry,
        check: impl Fn() -> Result<()>,
    ) -> Result<Prepared> {
        check()?;
        let artifact = self
            .core
            .call("prepare", json!({"model":self.target.model,"entry":entry}))?;
        check()?;
        Ok(serde_json::from_value(artifact)?)
    }

    pub(super) fn close(&self) -> Result<()> {
        Ok(())
    }

    pub(super) fn retire(&self) -> Result<()> {
        Ok(())
    }
}

type Pause = (
    String,
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);
static CHECKPOINT: Mutex<Option<Pause>> = Mutex::new(None);

pub(crate) fn legacy_model_fixture(method: &str, args: Vec<String>) -> Result<RpcResponse> {
    let id = uuid::Uuid::new_v4().to_string();
    let request = serde_json::from_value(json!({
        "v": PROTOCOL_V, "id": id, "operation_id": id,
        "method": method, "args": args, "scope": current_scope(),
    }))?;
    let (tx, _rx) = std::sync::mpsc::channel();
    Ok(dispatch(request, &tx))
}

pub(crate) fn check_shadow_admission_fixture() -> Result<()> {
    for args in [
        vec!["recall".into()],
        vec!["list".into()],
        vec!["show".into()],
        vec!["status".into()],
        vec!["diary".into()],
        vec!["diary-search".into()],
        vec!["diary-fragment".into()],
        vec!["memory-revision".into()],
        vec!["remember".into()],
        vec!["update".into()],
        vec!["forget".into()],
        vec!["restore".into()],
        vec!["tree".into()],
        vec!["chain".into()],
        vec!["classify".into()],
        vec!["sync".into()],
        vec!["query-log".into(), "--stats".into()],
        vec!["query-log".into(), "--progress-id".into(), "mark".into(), "--stats".into()],
        vec!["query-log".into(), "mark".into(), "id".into(), "--good".into()],
        vec!["doctor".into()],
        vec!["model".into(), "engine".into()],
        vec!["model".into(), "engine".into(), "--json".into()],
    ] {
        assert!(!model_switch_blocks_args(&args), "{args:?}");
        if is_readonly_query_log(&args) || is_readonly_model_query(&args) {
            assert!(!is_exclusive(&args), "{args:?} must not take write queue");
        }
    }
    assert!(is_exclusive(&["query-log".into(), "mark".into(), "id".into(), "--good".into()]));
    assert!(is_exclusive(&["model".into(), "engine".into(), "gpu".into()]));
    for args in [
        vec!["login".into()],
        vec!["logout".into()],
        vec!["register".into()],
        vec!["keygen".into()],
        vec!["config".into(), "set".into(), "k".into(), "v".into()],
        vec!["session".into(), "clear".into()],
        vec!["agent-config".into(), "set".into(), "k=v".into()],
        vec!["sync-reset".into()],
        vec!["account".into(), "use".into(), "x".into()],
        vec!["space".into(), "use".into(), "x".into()],
        vec!["fivekeys".into()],
        vec!["super-reset".into()],
        vec!["model".into(), "engine".into(), "gpu".into()],
        vec!["reembed".into()],
        vec!["import".into()],
        vec!["backup".into()],
        vec!["doctor".into(), "--fix".into()],
    ] {
        assert!(model_switch_blocks_args(&args), "{args:?}");
    }
    let gate = shared_exclusive();
    let held = gate.acquire(true);
    let (reply, result) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        mark_worker();
        let _ = reply.send(capture_scoped(&current_scope(), vec!["status".to_owned()]));
    });
    let status = result.recv_timeout(Duration::from_secs(2));
    drop(held);
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("status fixture panicked"))?;
    assert!(status?.is_ok());
    for args in [
        vec!["query-log".into(), "--limit=1".into(), "--stats".into()],
        vec!["diary".into()],
        vec!["model".into(), "engine".into()],
    ] {
        let id = uuid::Uuid::new_v4().to_string();
        let request: RpcRequest = serde_json::from_value(json!({
            "v": PROTOCOL_V, "id": id, "operation_id": id,
            "method": "cli.exec", "args": args, "scope": current_scope(),
        }))?;
        validate_request_scope(&request)
            .map_err(|(code, msg)| anyhow::anyhow!("{code}: {msg}"))?;
        capture_scoped(&current_scope(), args)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
    }
    Ok(())
}

pub(crate) fn pause_after_checkpoint(
    model: &str,
) -> Result<(std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>)> {
    let (signal, arrived) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    *CHECKPOINT
        .lock()
        .map_err(|_| anyhow::anyhow!("checkpoint fixture poisoned"))? =
        Some((model.to_owned(), signal, resume));
    Ok((arrived, release))
}

pub(super) fn after_checkpoint(model: &str, check: &impl Fn() -> Result<()>) -> Result<()> {
    let pause = {
        let mut slot = CHECKPOINT
            .lock()
            .map_err(|_| anyhow::anyhow!("checkpoint fixture poisoned"))?;
        slot.take_if(|(target, _, _)| target == model)
    };
    if let Some((_, signal, resume)) = pause {
        signal.send(())?;
        loop {
            check()?;
            match resume.recv_timeout(Duration::from_millis(10)) {
                Ok(()) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}
