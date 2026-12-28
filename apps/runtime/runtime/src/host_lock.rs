//! Hold the installation takeover or directory SQLite lock for a local host.
//! This grants no maintenance, launch, credential, or business authority.
use anyhow::{Context, Result};
use respire_client_host::lock::LibraryLock;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use super::startup_control::{checked_path, hold::BoundExclusion, read_frame, takeover_directory, verify_lock_files, write_frame};

const SCHEMA: u32 = 1;
const MAX_HOLD_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_TAKEOVER_WAIT_MS: u64 = 60_000;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Acquire {
    schema_version: u32,
    kind: String,
    installation_root: PathBuf,
    directory: PathBuf,
    wait_ms: u64,
    controller_pid: u32,
    controller_birth: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Held {
    schema_version: u32,
    guard_id: String,
    directory: PathBuf,
    helper_pid: u32,
    helper_birth: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Release {
    guard_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Released {
    schema_version: u32,
    guard_id: String,
}

pub(crate) fn run() -> Result<i32> {
    let request: Acquire = read_frame(&mut std::io::stdin().lock())?;
    validate_controller(&request)?;
    let pid = request.controller_pid;
    let birth = request.controller_birth.clone();
    std::thread::Builder::new()
        .name("host-lock-controller".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(300));
            match super::startup_identity::process_birth(pid) {
                Ok(Some(actual)) if actual == birth => {}
                Ok(_) => {
                    eprintln!("host lock controller exited or its PID was reused");
                    std::process::exit(2);
                }
                Err(error) => {
                    eprintln!("host lock controller verification failed: {error:#}");
                    std::process::exit(2);
                }
            }
        })?;
    let (release_send, release_receive) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("host-lock-input".into())
        .spawn(
            move || match read_frame::<Release>(&mut std::io::stdin().lock()) {
                Ok(release) => {
                    let _ = release_send.send(release);
                }
                Err(error) => {
                    eprintln!("host lock input ended or failed: {error:#}");
                    std::process::exit(2);
                }
            },
        )?;

    let configured_root = checked_path(&respire_app::service::main_data_dir())?;
    let (guard, directory) = acquire_requested(&request, &configured_root)?;
    let exclusion = BoundExclusion::start(guard, MAX_HOLD_TIMEOUT)?;
    let guard_id = uuid::Uuid::new_v4().to_string();
    let held = Held {
        schema_version: SCHEMA,
        guard_id: guard_id.clone(),
        directory: directory.clone(),
        helper_pid: std::process::id(),
        helper_birth: super::startup_identity::process_birth(std::process::id())?
            .context("host lock helper birth unavailable")?,
    };
    exclusion.verify_directory(&directory)?;
    validate_controller(&request)?;
    anyhow::ensure!(
        checked_path(&respire_app::service::main_data_dir())? == configured_root,
        "host lock installation root changed while waiting for lock"
    );
    anyhow::ensure!(!exclusion.remaining().is_zero(), "host lock timed out");
    write_frame(&mut std::io::stdout().lock(), &held)?;

    let release = wait_for_release(&release_receive, exclusion.remaining())?;
    anyhow::ensure!(release.guard_id == guard_id, "host lock guard ID mismatch");
    exclusion.verify_directory(&directory)?;
    exclusion.release()?;
    write_frame(
        &mut std::io::stdout().lock(),
        &Released {
            schema_version: SCHEMA,
            guard_id,
        },
    )?;
    Ok(0)
}

fn validate_controller(request: &Acquire) -> Result<()> {
    anyhow::ensure!(
        request.schema_version == SCHEMA,
        "unsupported host lock schema"
    );
    anyhow::ensure!(
        request.controller_pid > 0
            && request.controller_pid != std::process::id()
            && !request.controller_birth.is_empty()
            && super::startup_identity::process_birth(request.controller_pid)?.as_deref()
                == Some(request.controller_birth.as_str()),
        "host lock controller identity mismatch"
    );
    Ok(())
}

fn acquire_requested(request: &Acquire, configured_root: &Path) -> Result<(LibraryLock, PathBuf)> {
    anyhow::ensure!(
        checked_path(&request.installation_root)? == configured_root,
        "host lock installation root does not match configuration"
    );
    match request.kind.as_str() {
        "takeover" => {
            let expected = configured_root.join("runtime/takeover");
            anyhow::ensure!(
                checked_path(&request.directory)? == expected,
                "host lock takeover directory mismatch"
            );
            let directory = takeover_directory(configured_root)?;
            anyhow::ensure!(directory == expected, "host lock takeover path changed");
            let wait = Duration::from_millis(request.wait_ms.min(MAX_TAKEOVER_WAIT_MS));
            let guard =
                LibraryLock::acquire(&directory, wait).context("host takeover lock unavailable")?;
            Ok((guard, directory))
        }
        "directory" => {
            anyhow::ensure!(
                request.wait_ms == 0,
                "directory host lock does not accept wait_ms"
            );
            let directory = checked_path(&request.directory)?;
            if directory != configured_root {
                let metadata = fs::symlink_metadata(&directory)
                    .context("host lock directory does not exist")?;
                anyhow::ensure!(
                    !metadata.file_type().is_symlink() && metadata.is_dir(),
                    "host lock directory must be a real directory"
                );
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    anyhow::ensure!(
                        metadata.file_attributes() & 0x400 == 0,
                        "host lock directory contains a reparse point"
                    );
                }
            }
            verify_lock_files(&directory)?;
            let guard = LibraryLock::acquire(&directory, Duration::ZERO)
                .context("host directory lock unavailable")?;
            Ok((guard, directory))
        }
        other => anyhow::bail!("unsupported host lock kind: {other}"),
    }
}

fn wait_for_release(
    input: &std::sync::mpsc::Receiver<Release>,
    timeout: Duration,
) -> Result<Release> {
    match input.recv_timeout(timeout) {
        Ok(release) => Ok(release),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => anyhow::bail!("host lock timed out"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            anyhow::bail!("host lock input disconnected")
        }
    }
}
