# Design: Windows Windowless Runtime, One-Shot Autostart & Subprocess Cleanup

## 1. Native Win32 TCP Listener Lookup (`respire_spawn::tcp_listener_pid_on`)

Both `apps/runtime/crates/commands/src/net_rpc.rs` and `apps/cli/crates/commands/src/rpc.rs` enforce `unsafe_code = "forbid"`.
All Win32 FFI lives inside `apps/runtime/spawn` and `apps/cli/spawn` via `windows-sys`:
- Call `GetExtendedTcpTable` with `AF_INET` and `TCP_TABLE_OWNER_PID_LISTENER`, using an aligned `Vec<u32>` buffer and bounded retries on `ERROR_INSUFFICIENT_BUFFER`.
- Match rows with `dwState == MIB_TCP_STATE_LISTEN` and `u16::from_be(row.dwLocalPort as u16) == port`, returning `Ok(Some(row.dwOwningPid))` when `dwOwningPid != 0`.
- Eliminates `netstat.exe` subprocesses, console popups, and OEM locale parsing issues.

## 2. Windows Console Self-Detach in `rsrs-runtime`

- `Flags` in `apps/runtime/runtime/src/main.rs` adds `--foreground` (`foreground: bool`).
- On Windows, before consuming `RSRS_RUNTIME_BOOT_TOKEN` into `serve_command`, check `should_detach_console(foreground, already_detached, has_plugin_channel, has_console)`:
  - `has_console`: `respire_spawn::has_console_window()` (`!GetConsoleWindow().is_null()`).
  - `already_detached`: `RSRS_RUNTIME_DETACHED_CHILD` env var (cleared immediately on entry).
  - `has_plugin_channel`: `RSRS_HOST_PLUGIN_CHANNEL` env var.
- When `true`, `respire_spawn::spawn_detached_self` re-launches `current_exe()` with original arguments, `RSRS_RUNTIME_DETACHED_CHILD=1`, optional `RSRS_RUNTIME_BOOT_TOKEN`, null stdio, and `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, then exits `0`.
- Client2 and CLI detached launches already pass `CREATE_NO_WINDOW` (`GetConsoleWindow() == NULL`), so they never trigger a second hop and `health.pid == child.pid` checks remain exact.

## 3. Windows One-Shot `rsrs runtime supervise`

- Preserve the existing Task Scheduler entry (`rsrs.exe runtime supervise --data-dir "<root>"`) so existing registrations and `task_guard` validation remain compatible.
- On `#[cfg(windows)]`, `supervise(data_dir)` runs `supervise_windows_oneshot`:
  - Does NOT call `confine_supervisor_tree()` (`KILL_ON_JOB_CLOSE`).
  - Checks `supervise_may_run` and reuses an already-running owned Runtime (`health.managed_id == config.id`) if present.
  - Otherwise spawns `rsrs-runtime.exe serve --data-dir <registered_root> --supervised` via `launch_authorization::spawn_managed_detached_runtime` (`detached = true`, `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`), waits up to 90s for `/api/health` matching `runtime_pid` and `instance_id`, applies `configure_background_owner` and best-effort `unlock_if_needed`, and exits `0`.
  - In `autostart remove` without `--stop`, also block removal if an owned Runtime is actively running (`managed_id == config.id`), because the Windows one-shot task state is `Ready` after `rsrs.exe` exits.

## 4. Subprocess Window Suppression & Guardrail

- Add `CREATE_NO_WINDOW` (`0x0800_0000`) to Windows `taskkill` in `apps/cli/cli/src/rpc/owner.rs` and `apps/cli/crates/commands/src/rpc/process.rs`, and `cmd.exe` in `apps/cli/crates/commands/src/hooks.rs`.
- Add `configurePluginCommand(cmd)` for Windows under `apps/client2/internal/desktop/` (`HideWindow: true, CreationFlags: windows.CREATE_NO_WINDOW`) called by `runPluginCommand` in `apps/client2/internal/desktop/plugins.go`.
- Enforce in `scripts/check-guardrails.mjs` that non-test Rust sources under `apps/runtime/` and `apps/cli/` do not spawn `netstat` and Client2 keeps `CREATE_NO_WINDOW` for plugin commands.
