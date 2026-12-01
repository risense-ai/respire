//! Start `rsrs --runtime-internal` without keeping the caller's stdout pipe open.
//!
//! On Windows, `CreateProcess` with `bInheritHandles = TRUE` copies every
//! inheritable handle, not only the stdio slots. A piped parent then never
//! sees EOF. The inherit bit is cleared only for the duration of the spawn.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

mod confinement;
pub mod durable;
mod file_lock;
pub use file_lock::FileLock;
pub use confinement::is_restricted;
mod control;
pub use control::spawn_control_helper;

#[cfg(windows)]
mod supervisor_job;
#[cfg(windows)]
pub use supervisor_job::confine_supervisor_tree;

#[cfg(target_os = "linux")]
mod linux_process_identity;
#[cfg(target_os = "linux")]
pub use linux_process_identity::{terminate_runtime, ProcessIdentity};

#[cfg(windows)]
mod process_identity;
#[cfg(windows)]
pub use process_identity::{
    process_birth, process_identity, runtime_process_identity, terminate_runtime, ProcessIdentity,
};
#[cfg(windows)]
mod tcp_listener;
#[cfg(windows)]
pub use tcp_listener::tcp_listener_pid_on;

#[cfg(windows)]
mod winml;
#[cfg(windows)]
pub use winml::{install_accelerators, replace_provider_manifest};

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Short-lived host service-manager clients must not retain the calling CLI's
/// unrelated inheritable output handles on Windows or open a console window.
pub fn spawn_host_control(command: &mut Command) -> io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW); // Same user/token, no console window.
        return without_inherited_stdio(|| command.spawn());
    }
    #[cfg(not(windows))]
    {
        command.spawn()
    }
}

/// A compatibility host owns this backend for its entire lifetime. Linux's
/// kernel closes the orphan window even when the host cannot run cleanup.
/// This is forced containment, never proof of a normal application drain.
pub fn spawn_owned_runtime(command: &mut Command) -> io::Result<std::process::Child> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id();
        // SAFETY: only async-signal-safe system calls run after fork; no locks,
        // allocation or unrelated process signalling occurs in this callback.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
    }
    spawn_host_control(command)
}

pub fn spawn_runtime(exe: &Path) -> io::Result<std::process::Child> {
    spawn_runtime_with_boot_token(exe, None)
}

/// A non-secret maintenance operation identifier lets the replacement child
/// prove it belongs to the host's still-fenced startup, before accepting work.
pub fn spawn_runtime_with_boot_token(
    exe: &Path,
    token: Option<&str>,
) -> io::Result<std::process::Child> {
    spawn_binary_with_boot_token(
        exe,
        &[std::ffi::OsString::from("--runtime-internal")],
        token,
    )
}

/// Spawn an external binary (typically the managed `rsrs-runtime`) detached from
/// the caller's console and stdio, with an optional boot-token environment.
///
/// The legacy `spawn_runtime`/`spawn_runtime_with_boot_token` pair forwards here
/// with the historical `--runtime-internal` argument.
pub fn spawn_binary_with_boot_token(
    exe: &Path,
    args: &[std::ffi::OsString],
    token: Option<&str>,
) -> io::Result<std::process::Child> {
    spawn_detached(exe, args, token, false)
}

/// A detached, same-user child with one private startup response pipe.
pub fn spawn_binary_with_readiness(
    exe: &Path,
    args: &[std::ffi::OsString],
) -> io::Result<std::process::Child> {
    spawn_detached(exe, args, None, true)
}

fn build_detached_runtime_command(
    exe: &Path,
    args: &[std::ffi::OsString],
    token: Option<&str>,
    readiness: bool,
) -> Command {
    let mut command = Command::new(exe);
    command
        .env_remove("RSRS_RUNTIME_BOOT_TOKEN")
        .env_remove("RSRS_HOST_PLUGIN_CHANNEL")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    #[cfg(windows)]
    command.env("RSRS_RUNTIME_DETACHED_CHILD", "1");
    if let Some(token) = token {
        command.env("RSRS_RUNTIME_BOOT_TOKEN", token);
    }
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(if readiness { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::null());
    command
}

fn spawn_detached(exe: &Path, args: &[std::ffi::OsString], token: Option<&str>, readiness: bool)
    -> io::Result<std::process::Child> {
    let mut command = build_detached_runtime_command(exe, args, token, readiness);
    spawn_detached_command(&mut command)
}

/// Spawn a same-user child independent of its launching process.
pub fn spawn_detached_command(command: &mut Command) -> io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        configure_detached_command(command);
        return without_inherited_stdio(|| command.spawn());
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt;
        // A new session so the runtime is not signaled when the short-lived client exits.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn()
    }
}

#[cfg(windows)]
fn without_inherited_stdio<T>(f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let saved = [
        prepare(io::stdin())?,
        prepare(io::stdout())?,
        prepare(io::stderr())?,
    ];
    let result = f();
    for slot in saved {
        restore(slot);
    }
    result
}

#[cfg(windows)]
struct Saved {
    handle: windows_sys::Win32::Foundation::HANDLE,
    flags: u32,
}

#[cfg(windows)]
fn prepare(pipe: impl std::os::windows::io::AsRawHandle) -> io::Result<Option<Saved>> {
    use windows_sys::Win32::Foundation::{
        GetHandleInformation, SetHandleInformation, HANDLE_FLAG_INHERIT,
    };
    let handle = pipe.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    let mut flags = 0u32;
    let known = unsafe { GetHandleInformation(handle, &mut flags) };
    if known == 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(6) {
            return Ok(None);
        }
        return Err(err);
    }
    if flags & HANDLE_FLAG_INHERIT == 0 {
        return Ok(None);
    }
    let cleared = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    if cleared == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(Saved { handle, flags }))
}

/// Generic detached process flags; never set RSRS_RUNTIME_DETACHED_CHILD here
/// (only build_detached_runtime_command sets it).
#[cfg(windows)]
fn configure_detached_command(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(windows)]
fn restore(slot: Option<Saved>) {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    if let Some(slot) = slot {
        if slot.flags & HANDLE_FLAG_INHERIT != 0 {
            let _ = unsafe {
                SetHandleInformation(slot.handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)
            };
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{build_detached_runtime_command, configure_detached_command};
    use std::ffi::{OsStr, OsString};
    use std::path::Path;
    use std::process::Command;

    #[test]
    fn detached_runtime_command_sets_marker_without_polluting_generic_detached() {
        let runtime_cmd = build_detached_runtime_command(
            Path::new("rsrs-runtime.exe"),
            &[OsString::from("serve")],
            None,
            false,
        );
        assert!(runtime_cmd
            .get_envs()
            .any(|(k, v)| k == OsStr::new("RSRS_RUNTIME_DETACHED_CHILD") && v == Some(OsStr::new("1"))));

        let mut generic_cmd = Command::new("helper.exe");
        configure_detached_command(&mut generic_cmd);
        assert!(!generic_cmd
            .get_envs()
            .any(|(k, _)| k == OsStr::new("RSRS_RUNTIME_DETACHED_CHILD")));
    }
}
