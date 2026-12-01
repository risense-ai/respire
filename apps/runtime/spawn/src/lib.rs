//! Private control helpers, process identity checks and durable file operations.
//!
//! On Windows, `CreateProcess` with `bInheritHandles = TRUE` copies every
//! inheritable handle, not only the stdio slots. A piped parent then never
//! sees EOF. The inherit bit is cleared only for the duration of the spawn.

use std::io;
use std::process::Command;

mod confinement;
pub mod durable;
pub mod owner_credential;
pub use confinement::is_restricted;
mod probe;
pub use probe::{
    spawn_control_helper, spawn_probe_helper, verify_control_parent, watch_control_parent,
    watch_probe_parent, ProbeChild,
};

#[cfg(unix)]
pub fn effective_uid() -> u32 {
    // SAFETY: POSIX `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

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
pub fn has_console_window() -> bool {
    // SAFETY: `GetConsoleWindow` takes no arguments and returns HWND or null.
    unsafe { !windows_sys::Win32::System::Console::GetConsoleWindow().is_null() }
}

#[cfg(windows)]
pub fn spawn_detached_self(
    exe: &std::path::Path,
    args: &[std::ffi::OsString],
    boot_token: Option<&str>,
) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut command = Command::new(exe);
    command
        .args(args)
        .env("RSRS_RUNTIME_DETACHED_CHILD", "1")
        .env_remove("RSRS_RUNTIME_BOOT_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    if let Some(token) = boot_token {
        command.env("RSRS_RUNTIME_BOOT_TOKEN", token);
    }
    without_inherited_stdio(|| command.spawn())?;
    Ok(())
}

/// Short-lived host service-manager clients must not retain the calling CLI's
/// unrelated inheritable output handles on Windows or open a console window.
pub fn spawn_host_control(command: &mut Command) -> io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, same user/token.
        return without_inherited_stdio(|| command.spawn());
    }
    #[cfg(not(windows))]
    {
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
