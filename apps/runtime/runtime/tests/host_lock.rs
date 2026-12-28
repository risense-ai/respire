//! Real private-channel checks for --host-lock-internal in isolated temp profiles.
use anyhow::{Context, Result};
use respire_client_host::lock::LibraryLock;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

const SCHEMA: u32 = 1;

#[derive(Debug, Serialize)]
struct Acquire {
    schema_version: u32,
    kind: String,
    installation_root: PathBuf,
    directory: PathBuf,
    wait_ms: u64,
    controller_pid: u32,
    controller_birth: String,
}

#[derive(Debug, Deserialize)]
struct Held {
    schema_version: u32,
    guard_id: String,
    directory: PathBuf,
    helper_pid: u32,
    helper_birth: String,
}

#[derive(Debug, Serialize)]
struct Release {
    guard_id: String,
}

#[derive(Debug, Deserialize)]
struct Released {
    schema_version: u32,
    guard_id: String,
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("host-lock-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        Ok(Self(root.canonicalize()?))
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rsrs-runtime"));
        cmd.arg("--host-lock-internal")
            .env("RSRS_DATA_DIR", &self.0)
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env_remove("RSRS_RUNTIME_BOOT_TOKEN")
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .env_remove("RSRS_RPC_TOKEN")
            .env_remove("RSRS_CLIENT_ONLY")
            .env_remove("RSRS_NO_AUTOSTART")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn request(&self, kind: &str, directory: PathBuf, wait_ms: u64) -> Result<Acquire> {
        let pid = std::process::id();
        Ok(Acquire {
            schema_version: SCHEMA,
            kind: kind.to_owned(),
            installation_root: self.0.clone(),
            directory,
            wait_ms,
            controller_pid: pid,
            controller_birth: process_birth(pid)?,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn process_birth(pid: u32) -> Result<String> {
    #[cfg(windows)]
    {
        return respire_spawn::process_birth(pid)?
            .map(|value| value.to_string())
            .context("fixture birth");
    }
    #[cfg(target_os = "linux")]
    {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        return Ok(stat
            .rsplit_once(')')
            .context("fixture stat")?
            .1
            .split_whitespace()
            .nth(19)
            .context("fixture birth")?
            .to_owned());
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .env("LC_ALL", "C")
            .output()?;
        anyhow::ensure!(output.status.success(), "fixture process inspection failed");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }
}

fn send(input: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    input.write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
    input.write_all(&bytes)?;
    input.flush()?;
    Ok(())
}

fn receive<T: DeserializeOwned>(output: &mut impl Read) -> Result<T> {
    let mut size = [0; 4];
    output.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    let mut bytes = vec![0; size];
    output.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn spawn_acquire(fixture: &Fixture, req: &Acquire) -> Result<(Process, Held)> {
    let mut child = Process(fixture.command().spawn()?);
    let stdin = child.0.stdin.as_mut().context("stdin")?;
    send(stdin, req)?;
    let stdout = child.0.stdout.as_mut().context("stdout")?;
    let held: Held = receive(stdout)?;
    assert_eq!(held.schema_version, SCHEMA);
    assert_eq!(held.helper_pid, child.0.id());
    assert!(!held.helper_birth.is_empty());
    Ok((child, held))
}

#[test]
fn takeover_lock_excludes_competing_owner_and_releases_cleanly() -> Result<()> {
    let fixture = Fixture::new()?;
    let takeover = fixture.0.join("runtime/takeover");
    let req = fixture.request("takeover", takeover.clone(), 5_000)?;
    let (mut child, held) = spawn_acquire(&fixture, &req)?;
    assert_eq!(held.directory.canonicalize()?, takeover.canonicalize()?);

    assert!(
        LibraryLock::acquire(&takeover, Duration::ZERO).is_err(),
        "takeover lock must exclude LibraryLock"
    );

    send(
        child.0.stdin.as_mut().context("stdin")?,
        &Release {
            guard_id: held.guard_id.clone(),
        },
    )?;
    let released: Released = receive(child.0.stdout.as_mut().context("stdout")?)?;
    assert_eq!(released.schema_version, SCHEMA);
    assert_eq!(released.guard_id, held.guard_id);
    assert!(child.0.wait()?.success());

    let reacquired = LibraryLock::acquire(&takeover, Duration::ZERO)?;
    drop(reacquired);
    Ok(())
}

#[test]
fn directory_lock_excludes_and_releases_on_disconnect() -> Result<()> {
    let fixture = Fixture::new()?;
    let req = fixture.request("directory", fixture.0.clone(), 0)?;
    let (mut child, held) = spawn_acquire(&fixture, &req)?;
    assert_eq!(held.directory.canonicalize()?, fixture.0.canonicalize()?);

    assert!(
        LibraryLock::acquire(&fixture.0, Duration::ZERO).is_err(),
        "directory lock must exclude LibraryLock"
    );

    drop(child.0.stdin.take());
    let status = child.0.wait()?;
    assert!(!status.success(), "EOF without release must fail closed");

    let reacquired = LibraryLock::acquire(&fixture.0, Duration::ZERO)?;
    drop(reacquired);
    Ok(())
}

#[test]
fn rejects_invalid_requests() -> Result<()> {
    let fixture = Fixture::new()?;
    let other_root = Fixture::new()?;
    let missing_dir = fixture.0.join("does-not-exist");

    let cases = [
        fixture.request("directory", fixture.0.clone(), 100)?,
        fixture.request("directory", missing_dir, 0)?,
        fixture.request("takeover", fixture.0.clone(), 1000)?,
        Acquire {
            installation_root: other_root.0.clone(),
            ..fixture.request("takeover", fixture.0.join("runtime/takeover"), 1000)?
        },
        fixture.request("unknown", fixture.0.clone(), 0)?,
    ];

    for req in cases {
        let mut child = Process(fixture.command().spawn()?);
        send(child.0.stdin.as_mut().context("stdin")?, &req)?;
        drop(child.0.stdin.take());
        let status = child.0.wait()?;
        assert!(!status.success(), "expected failure for request {req:?}");
    }
    Ok(())
}
