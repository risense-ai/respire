# Delta Specification: Windows One-Shot Windowless Autostart & Subprocess Suppression (Change 011)

## ADDED Requirements

### Requirement: [REQ-CLI-006] Windows One-Shot Windowless Autostart & Subprocess Suppression
On Windows, `rsrs runtime supervise --data-dir <root>` MUST act as a one-shot windowless launcher: it MUST NOT bind `KILL_ON_JOB_CLOSE` to the scheduled task console or remain resident in a foreground terminal window; instead, it MUST verify registration ownership, reuse an active owned Runtime or launch `rsrs-runtime serve --supervised` detached with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, wait for `/api/health` readiness and unlock, and exit `0`. Unlike Unix's resident supervisor retry loop, this Windows one-shot launcher intentionally omits post-exit crash recovery (tracked for follow-up work under `risense-ai/respire#179`). Furthermore, `autostart remove` without `--stop` MUST fail closed when an owned Runtime is actively running, and Windows CLI/Client2 subprocess invocations (`taskkill`, `cmd.exe` hooks, and Client2 `runPluginCommand`) MUST set `CREATE_NO_WINDOW`.

#### Scenario: Windows logon autostart launches Runtime windowlessly and exits
- **GIVEN** an enabled Windows autostart registration for `<root>`
- **WHEN** Task Scheduler invokes `rsrs.exe runtime supervise --data-dir <root>`
- **THEN** `rsrs.exe` SHALL launch `rsrs-runtime.exe serve --supervised` with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`, verify readiness, and exit `0` without leaving a console window open or killing the Runtime on exit.

#### Scenario: Autostart remove rejects removal while owned Runtime is running
- **GIVEN** an enabled Windows autostart registration whose one-shot `rsrs.exe` launcher has exited while its owned `rsrs-runtime.exe` is still serving
- **WHEN** the user runs `rsrs runtime autostart remove` without `--stop`
- **THEN** the CLI SHALL detect the running owned Runtime and refuse removal.
