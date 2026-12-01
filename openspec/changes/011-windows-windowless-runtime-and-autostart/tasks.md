# Tasks: Change 011 — Windows Windowless Runtime, One-Shot Autostart & Subprocess Cleanup

## 1. Resource & Spec Sync
- [x] Author Change 011 `proposal.md`, `design.md`, `tasks.md`, and delta specs under `openspec/changes/011-windows-windowless-runtime-and-autostart/`.
- [x] Sync `REQ-CLI-006` into `openspec/specs/cli-and-mcp/spec.md` and `openspec/feature-inventory.json`, and sync `Windows Windowless Runtime Detach & Native TCP Listener Lookup` into `openspec/specs/architecture-guardrails/spec.md`.
- [x] Run `validate-openspec.mjs`, `check-guardrails.mjs`, and `check-feature-inventory.mjs` and commit Resource artifacts first.

## 2. Runtime (`apps/runtime`)
- [x] Add `Win32_NetworkManagement_IpHelper`, `Win32_Networking_WinSock`, and `Win32_System_Console` features to `apps/runtime/spawn/Cargo.toml`.
- [x] Implement `tcp_listener_pid_on`, `has_console_window`, and `spawn_detached_self` in `apps/runtime/spawn` with unit tests.
- [x] Replace `netstat` in `apps/runtime/crates/commands/src/net_rpc.rs` with `respire_spawn::tcp_listener_pid_on` and update `net_rpc/tests.rs`.
- [x] Add `--foreground` flag and Windows console self-detach logic in `apps/runtime/runtime/src/main.rs` with unit tests.

## 3. CLI (`apps/cli`)
- [x] Add `Win32_NetworkManagement_IpHelper` and `Win32_Networking_WinSock` features and `tcp_listener_pid_on` to `apps/cli/spawn` with unit tests.
- [x] Replace `netstat` in `apps/cli/crates/commands/src/rpc.rs` and add `CREATE_NO_WINDOW` to `taskkill` and `cmd.exe` hooks.
- [x] Export `spawn_managed_detached_runtime` in `launch_authorization.rs`, convert Windows `supervise()` in `supervise.rs` to one-shot detached launch without `KILL_ON_JOB_CLOSE`, and guard `autostart remove` against live owned Runtimes.

## 4. Client2 & Guardrails
- [x] Add `configurePluginCommand` (`HideWindow: true, CreationFlags: CREATE_NO_WINDOW`) for Windows under `apps/client2/internal/desktop/` with unit tests.
- [x] Add Windows `netstat` prohibition and Client2 `CREATE_NO_WINDOW` check to `scripts/check-guardrails.mjs`.
- [x] Run all governance gates, Rust tests, and Go tests, then commit implementation with `Fixes risense-ai/respire#179`.
