use super::*;
use crate::{profiles::Selection, Prepared};
use respire_protocol::MemoryEntry;
use std::path::{Path, PathBuf};

static CANDIDATE: Mutex<Option<Arc<Process>>> = Mutex::new(None);
static PROBE: Mutex<Option<Arc<Process>>> = Mutex::new(None);

/// A single-use, local ONNX model lane. It receives unlocked text for the
/// typed prepare operation, never a Vault, database, or transport callback.
pub struct CandidateWorker {
    process: Arc<Process>,
    closed: bool,
    index_root: PathBuf,
    selection: Selection,
}

impl CandidateWorker {
    pub fn ensure_retired() -> Result<()> {
        let slot = CANDIDATE
            .lock()
            .map_err(|_| anyhow::anyhow!("candidate worker state poisoned"))?;
        Self::reap_previous(slot.as_deref())
    }

    /// The caller creates and exclusively owns the job-local directories.
    pub fn start(data_root: &Path, index_root: &Path, scratch_root: &Path, selection: Selection) -> Result<Self> {
        Self::start_in(&CANDIDATE, data_root, index_root, scratch_root, selection, None)
    }

    #[cfg(test)]
    fn start_inner(
        data_root: &Path,
        index_root: &Path,
        selection: Selection,
        fixture: Option<&Path>,
    ) -> Result<Self> {
        let scratch = data_root.join("scratch");
        std::fs::create_dir_all(&scratch)?;
        Self::start_in(&CANDIDATE, data_root, index_root, &scratch, selection, fixture)
    }

    fn start_in(
        slot: &Mutex<Option<Arc<Process>>>,
        data_root: &Path,
        index_root: &Path,
        scratch_root: &Path,
        selection: Selection,
        fixture: Option<&Path>,
    ) -> Result<Self> {
        anyhow::ensure!(
            selection.backend_profile.backend == "onnx",
            "candidate worker requires a local ONNX selection"
        );
        let data_root = data_root.canonicalize()?;
        let index_root = index_root.canonicalize()?;
        let scratch_root = scratch_root.canonicalize()?;
        anyhow::ensure!(
            index_root != data_root && index_root.starts_with(&data_root),
            "candidate index directory is outside its private job root"
        );
        anyhow::ensure!(
            scratch_root != data_root && scratch_root.starts_with(&data_root)
                && !scratch_root.starts_with(&index_root) && !index_root.starts_with(&scratch_root),
            "candidate scratch directory must be separate from its index and inside its private job root"
        );
        let mut slot = slot
            .lock()
            .map_err(|_| anyhow::anyhow!("candidate worker state poisoned"))?;
        anyhow::ensure!(!STOPPING.load(Ordering::Acquire), "Core is shutting down");
        Self::reap_previous(slot.as_deref())?;
        let process = start_process(&mut slot, Some(&scratch_root), fixture)?;
        Ok(Self {
            process,
            closed: false,
            index_root,
            selection,
        })
    }

    fn reap_previous(previous: Option<&Process>) -> Result<()> {
        if let Some(previous) = previous {
            anyhow::ensure!(
                previous.retired.load(Ordering::Acquire),
                "a candidate worker is already active"
            );
            previous.retire("previous candidate reap retry")?;
        }
        Ok(())
    }

    pub(crate) fn probe_report(selection: &Selection, dimensions: usize) -> Result<Value> {
        let root = tempfile::tempdir()?;
        let index = root.path().join("index");
        let scratch = root.path().join("scratch");
        std::fs::create_dir(&index)?;
        std::fs::create_dir(&scratch)?;
        let mut worker = Self::start_in(&PROBE, root.path(), &index, &scratch, selection.clone(), None)?;
        let result = worker.call("candidate_probe_report_v1", json!({"model":selection.model,"dimensions":dimensions}), || Ok(()));
        worker.close()?;
        root.close()?;
        result
    }

    /// Reap the owned child before disposing of its index tree.
    pub fn close(&mut self) -> Result<()> {
        if !self.closed {
            self.process.retire_with_grace("candidate lane closed", Duration::from_millis(1500))?;
            self.closed = true;
        }
        Ok(())
    }

    pub fn is_closed(&self) -> bool { self.closed }

    pub fn retire(&mut self) -> Result<()> {
        if !self.closed {
            self.process.retire("candidate lane failed or cancelled")?;
            self.closed = true;
        }
        Ok(())
    }

    pub fn probe(&mut self, check: impl FnMut() -> Result<()>) -> Result<Value> {
        self.call(
            "candidate_probe_v1",
            json!({"model":self.selection.model}),
            check,
        )
    }

    pub fn prepare(
        &mut self,
        entry: &MemoryEntry,
        check: impl FnMut() -> Result<()>,
    ) -> Result<Prepared> {
        let prepared = self.call(
            "candidate_prepare_v1",
            json!({"model":self.selection.model, "entry":entry}),
            check,
        )?;
        let prepared: Prepared = serde_json::from_value(prepared)?;
        anyhow::ensure!(
            !prepared.artifact.is_empty() && !prepared.artifact.starts_with(b"rsi1:"),
            "candidate did not return raw opaque artifact bytes"
        );
        Ok(prepared)
    }

    fn call(
        &mut self,
        operation: &str,
        payload: Value,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<Value> {
        check()?;
        let (sender, receiver) = mpsc::channel();
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.process
            .pending
            .lock()
            .map_err(|_| anyhow::anyhow!("candidate IPC state poisoned"))?
            .insert(
                id,
                Pending {
                    sender,
                    started: Instant::now(),
                },
            );
        let result = self.process.send(&RequestFrame {
            id,
            operation,
            payload: &payload,
            index_root: Some(self.index_root.clone()),
            transport: false,
            selection: Some(self.selection.clone()),
        });
        let receive = || -> Result<Value> {
            result?;
            loop {
                check()?;
                match receiver.recv_timeout(Duration::from_millis(50)) {
                    Ok(mut frame) => {
                        check()?;
                        anyhow::ensure!(
                            !self.process.retired.load(Ordering::Acquire)
                                && frame.get("callback").is_none(),
                            "candidate worker response is no longer admissible"
                        );
                        if let Some(error) = frame["error"].as_str() {
                            bail!("{error}");
                        }
                        return frame
                            .get_mut("result")
                            .map(Value::take)
                            .context("candidate worker result missing");
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        bail!("candidate worker disconnected")
                    }
                }
            }
        };
        receive().or_else(|error| match self.retire() {
            Ok(()) => Err(error),
            Err(retire) => Err(error.context(format!("candidate Core cleanup incomplete: {retire:#}"))),
        })
    }
}

impl Drop for CandidateWorker {
    fn drop(&mut self) {
        if !self.closed {
            if let Err(error) = self.retire() {
                eprintln!("candidate Core cleanup incomplete: {error}");
            }
        }
    }
}

pub(super) fn shutdown() -> Result<()> {
    for slot in [&CANDIDATE, &PROBE] {
        let slot = slot.lock().map_err(|_| anyhow::anyhow!("candidate worker state poisoned"))?;
        if let Some(worker) = slot.as_ref() {
            worker.retire("host shutdown")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
