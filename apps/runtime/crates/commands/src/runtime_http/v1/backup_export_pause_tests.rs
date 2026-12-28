#![cfg(test)]

use super::*;
use anyhow::Context;
use std::{
    path::Path,
    sync::{mpsc, Mutex},
    thread,
};

const WAIT: Duration = Duration::from_secs(5);
const TOKEN: &str = "synthetic-export-bearer";
static PAUSE: Mutex<Option<Pause>> = Mutex::new(None);

struct Pause {
    checks: usize,
    before_seal: bool,
    reached: mpsc::Sender<Arc<AtomicBool>>,
    resume: mpsc::Receiver<()>,
}

// The third check follows the first real 128-page SQLite backup step. The
// socket fixture's multi-megabyte database requires further copying afterward.
pub(super) fn checkpoint(cancelled: &Arc<AtomicBool>) -> Result<()> {
    pause(cancelled, false)
}

pub(super) fn before_seal(cancelled: &Arc<AtomicBool>) -> Result<()> {
    pause(cancelled, true)
}

fn pause(cancelled: &Arc<AtomicBool>, before_seal: bool) -> Result<()> {
    let pause = {
        let mut slot = PAUSE
            .lock()
            .map_err(|_| anyhow::anyhow!("copy pause poisoned"))?;
        let Some(pause) = slot.as_mut() else {
            return Ok(());
        };
        if pause.before_seal != before_seal {
            return Ok(());
        }
        pause.checks += 1;
        if !before_seal && pause.checks != 3 {
            return Ok(());
        }
        slot.take().context("copy pause missing")?
    };
    pause.reached.send(Arc::clone(cancelled))?;
    pause.resume.recv_timeout(WAIT)?;
    Ok(())
}

fn arm(before_seal: bool) -> Result<(mpsc::Receiver<Arc<AtomicBool>>, mpsc::Sender<()>)> {
    let (reached, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let mut slot = PAUSE
        .lock()
        .map_err(|_| anyhow::anyhow!("copy pause poisoned"))?;
    ensure!(slot.is_none(), "copy pause already armed");
    *slot = Some(Pause {
        checks: 0,
        before_seal,
        reached,
        resume: wait,
    });
    Ok((ready, resume))
}

fn wait_clean(root: &Path) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    loop {
        let pending = std::fs::read_dir(root)?
            .collect::<std::io::Result<Vec<_>>>()?
            .iter()
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".backup-export-")
            });
        if !pending {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "cancelled export retained its private stage"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn change_scope(action: impl FnOnce() -> Result<()>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match crate::rpc_serve::SCOPE_EXECUTION.try_write() {
            Ok(_identity) => return action(),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                anyhow::bail!("archive preparation retained the context-change fence: {error}")
            }
        }
    }
}

pub(super) fn verify_paused_copy(bound: SocketAddr, root: &Path) -> Result<()> {
    {
        let db = rusqlite::Connection::open_with_flags(
            respire_app::service::database_path(root)?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let pages: u64 = db.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        ensure!(
            pages > 128,
            "paused-copy fixture needs multiple backup steps"
        );
    }
    // Dropping the actual request future must revoke its worker while copying,
    // without waiting for either copy completion or the preparation deadline.
    let (ready, resume) = arm(false)?;
    let (abort, abort_handle) = mpsc::channel();
    let worker = thread::spawn(move || -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let request = Request::builder()
                    .uri("/v1/backups/export?space_id=main")
                    .header(header::HOST, bound.to_string())
                    .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                    .body(Body::empty())?;
                let task = tokio::spawn(super::get(bound, bound, request));
                abort.send(task.abort_handle())?;
                ensure!(
                    task.await.is_err_and(|error| error.is_cancelled()),
                    "cancelled export returned an archive"
                );
                Ok(())
            })
    });
    let outcome = (|| -> Result<()> {
        let handle = abort_handle.recv_timeout(WAIT)?;
        let cancelled = ready
            .recv_timeout(WAIT)
            .context("export did not yield during SQLite copying")?;
        change_scope(|| Ok(()))?;
        handle.abort();
        let deadline = Instant::now() + WAIT;
        while !cancelled.load(Ordering::Acquire) {
            ensure!(
                Instant::now() < deadline,
                "request cancellation waited for copying"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    let _ = resume.send(());
    let joined = worker
        .join()
        .map_err(|_| anyhow::anyhow!("cancelled export worker panicked"))?;
    outcome?;
    joined?;
    wait_clean(root)?;

    // Advance the actual serving generation under its context-change fence,
    // independently of request cancellation and Vault revocation.
    refuse_paused_export(bound, root, false, || {
        let generation = crate::rpc_worker::global_generation();
        crate::rpc_serve::advance_generation(generation)?;
        ensure!(
            crate::rpc_worker::global_generation() == generation + 1,
            "serving generation did not advance"
        );
        Ok(())
    })?;
    // A real HTTP request has a complete sanitized stage and authenticated
    // snapshot proof. Revocation must stop this stale proof publishing a header.
    refuse_paused_export(bound, root, true, respire_app::auth::clear_runtime_session)
}

fn refuse_paused_export(
    bound: SocketAddr,
    root: &Path,
    before_seal: bool,
    invalidate: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let (ready, resume) = arm(before_seal)?;
    let worker = thread::spawn(move || -> Result<()> {
        let response = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .timeout(2 * WAIT)
            .build()
            .get(&format!("http://{bound}/v1/backups/export?space_id=main"))
            .set("Authorization", &format!("Bearer {TOKEN}"))
            .call();
        ensure!(
            matches!(response, Err(ureq::Error::Status(503, _))),
            "stale export released an archive"
        );
        Ok(())
    });
    let outcome = (|| -> Result<()> {
        ready
            .recv_timeout(WAIT)
            .context("export did not yield at its revocation checkpoint")?;
        change_scope(invalidate)
    })();
    let _ = resume.send(());
    let joined = worker
        .join()
        .map_err(|_| anyhow::anyhow!("stale export worker panicked"))?;
    outcome?;
    joined?;
    wait_clean(root)
}
