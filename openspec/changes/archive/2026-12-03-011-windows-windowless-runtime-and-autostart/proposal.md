# Change 011: Windows Windowless Runtime, One-Shot Autostart & Subprocess Cleanup

Surfaces: cli-surface, runtime-surface, client2-host

## Why

On Windows 11, users experience foreground console windows and autostart instability when running Respire:
1. CLI logon autostart (`rsrs runtime autostart enable`) launches `rsrs.exe runtime supervise` directly under Task Scheduler (`InteractiveToken`), leaving a blank Windows Terminal window open; closing it sends `0xC000013A` and kills `rsrs-runtime.exe` via `KILL_ON_JOB_CLOSE` (see `risense-ai/respire#179`).
2. Launching `rsrs-runtime.exe serve` from a console session stays attached to a foreground console window unless explicitly requested with `--foreground`.
3. Runtime and CLI TCP listener lookup (`netstat.exe`), `taskkill`, `cmd.exe` hook execution, and Client2 `runPluginCommand` omit `CREATE_NO_WINDOW` on Windows, causing console popups when invoked from windowless hosts.

## Goals

- Keep `rsrs-runtime.exe` as a standard CUI binary; on Windows, self-relaunch detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` when `serve` starts with a visible console window (`GetConsoleWindow() != NULL`) and `--foreground` is not set.
- On Windows, make `rsrs runtime supervise --data-dir <root>` a one-shot launcher: start a managed detached windowless `rsrs-runtime.exe serve --supervised`, wait for readiness and unlock, and exit `0` immediately without binding `KILL_ON_JOB_CLOSE` or holding a foreground console window.
- Replace `netstat` subprocess invocations with Win32 `GetExtendedTcpTable` in Runtime and CLI, add `CREATE_NO_WINDOW` to remaining Windows subprocess calls (`taskkill`, `cmd.exe` hooks, Client2 `runPluginCommand`), and enforce a guardrail in `scripts/check-guardrails.mjs`.

## Non-Goals

- Switching `rsrs-runtime.exe` PE subsystem to `windows_subsystem = "windows"`.
- Adding a secondary polling scheduled task or a resident Windows watchdog process.
- Changing Linux (`systemd --user`) or macOS (`launchd`) `supervise` behavior.
