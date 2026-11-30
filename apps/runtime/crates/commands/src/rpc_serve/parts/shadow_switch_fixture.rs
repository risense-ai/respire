use respire_app::core_sdk::{Core, Prepared};
use std::path::Path;

static CALLS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn record(event: &'static str) -> std::io::Result<()> {
    CALLS.lock().map_err(|_| std::io::Error::other("fixture call log poisoned"))?.push(event);
    Ok(())
}

pub(crate) fn take_shadow_calls() -> Result<Vec<&'static str>> {
    let mut calls = CALLS.lock().map_err(|_| anyhow::anyhow!("fixture call log poisoned"))?;
    Ok(std::mem::take(&mut *calls))
}

#[test]
fn model_switch_cancelled_ipc_preserves_operation_stopped() {
    let stopped = anyhow::Error::new(model_progress::OperationStopped::Cancelled);
    let error = candidate_failure(stopped.context("candidate Core cleanup incomplete"));
    let error = after_pending_cleanup(error, Err(anyhow::anyhow!("database write failed")));
    assert_eq!(error.to_string(), "model operation cancelled");
    assert!(matches!(error.downcast_ref(), Some(model_progress::OperationStopped::Cancelled)));
}

pub(super) struct ModelJobRoot(tempfile::TempDir);

impl ModelJobRoot {
    fn create(base: &Path) -> std::io::Result<Self> {
        record("create")?;
        let root = tempfile::Builder::new().prefix("candidate-fixture-").tempdir_in(base)?;
        std::fs::create_dir(root.path().join("index"))?;
        std::fs::create_dir(root.path().join("scratch"))?;
        Ok(Self(root))
    }

    pub(super) fn claim_after_reclaim(base: &Path) -> std::io::Result<(Self, respire_spawn::owner_credential::ReclaimReport)> {
        record("reclaim")?;
        Ok((Self::create(base)?, Default::default()))
    }

    pub(super) fn slot_name(&self) -> &'static str {
        ".model-switch-slot-0"
    }

    pub(super) fn paths(&self) -> std::io::Result<(&Path, std::path::PathBuf, std::path::PathBuf)> {
        let root = self.0.path();
        Ok((root, root.join("index"), root.join("scratch")))
    }

    pub(super) fn remove_empty(self) -> std::io::Result<()> {
        record("cleanup")?;
        let path = self.0.keep();
        std::fs::remove_dir(path.join("scratch"))?;
        std::fs::remove_dir(path.join("index"))?;
        std::fs::remove_dir(path)
    }
}

pub(super) struct CandidateWorker {
    core: Core,
    closed: bool,
    target: Selection,
}

impl CandidateWorker {
    pub(super) fn ensure_retired() -> Result<()> {
        record("ensure_retired")?;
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
        Ok(Self { core, target, closed: false })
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

    pub(super) fn is_closed(&self) -> bool { self.closed }

    pub(super) fn close(&mut self) -> Result<()> {
        record("close")?;
        self.closed = true;
        Ok(())
    }

    pub(super) fn retire(&mut self) -> Result<()> {
        record("retire")?;
        self.closed = true;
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
