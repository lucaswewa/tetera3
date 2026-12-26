# ADR-0032: Power and the host's health on Windows

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.16

## Context

Tetera's power actions were written for WSL2 (its ADR-0024): `systemctl` restarted the service, a Windows task restarted WSL, and `shutdown.exe` was reached through WSL's interop. Its status read the host from Linux: `/proc/meminfo`, `statvfs`, and `nvidia-smi` on the `PATH`. Tetera3 runs on Windows itself (plan §1), as a service of the Service Control Manager, named `Tetera` and run as LocalSystem (plan Q5, P2.15).

What the phase stands on:

- **This laptop is the instrument.** An action that reboots it, or stops the service, isn't undone, and must never run by accident or from a test.
- **No unsafe code in `tetera-api-system`** (CLAUDE.md). Rust's standard library can't read a volume's free space, the memory, or ask the Service Control Manager anything. Windows' own programs can, as P1.18 asks `reg` for Windows' version and the GPUs.
- **A service can't restart itself in one step.** Its stop ends its process, and with it whatever in it asked for the start that should follow.
- **The server runs in a console too:** in development, in the tests' kit and in the app's end-to-end tests. There it is no service, and nothing of the Service Control Manager's restarts it.
- **The status follows events** (P1.18's): each device's, the jobs' and the lock's. The host has no events; it must be read, on a schedule.
- **P2.09's `Extensions`,** among the host's services, holds this start's load plan, with what came of each package: loaded, refused or failed.

## Decision

### The `power` Thing

Three actions, each in two steps, as Tetera's:

| Action | What it runs |
|---|---|
| `restart_service` | `powershell.exe -NoLogo -NoProfile -NonInteractive -Command "Restart-Service -Name Tetera -Force"`, started and left running |
| `reboot` | `shutdown.exe /r /t 5 /d p:0:0 /c "Tetera: the PC restarts"` |
| `shutdown` | `shutdown.exe /s /t 5 /d p:0:0 /c "Tetera: the PC shuts down"` |

- **Two steps.** `request` names an action, and is answered with a token, the commands it would run, and when it expires, 30 s later on the host's clock. `confirm` gives the token back, once; only then does anything run. A token is 128 random bits, from the operating system's generator (`getrandom`). One unknown, used or expired is refused, and the client asks again. At most 32 requests wait at once; a 33rd forgets the oldest.
- **A dry run** goes through both steps and logs each command instead of running it. A request asks for one with `dry_run`, or the server makes every request one with `[power] dry_run = true`. A dry-run server's programs also refuse, by themselves, every command that acts, whatever asks: a second guard behind the first, for the servers the tests start.
- **A hardware job refuses it.** A job that holds the instrument lock (`LockUse::Exclusive`: a move, a capture, a calibration, autofocus, a scan) queued or running refuses the request, naming each such job, its state and its ID, unless the request is `force`d. The confirmation looks again, as a job may have started since, and takes the token either way. A dry run is refused too, so that it shows what the action would meet.
- **Each step is logged,** as Tetera's: the request at `info`, a dry run's command at `info`, each command at `warn` before it runs, a failure at `error`, a refused token at `info`, and a forced action at `warn`.
- **The PC** is rebooted or shut down by `shutdown.exe`, after `[power] delay_s`, 5 s by default, so that the answer reaches the client first; `shutdown /a` cancels within the wait. `/d p:0:0` records it in Windows' log as planned.

### Restarting the service

- **Through the Service Control Manager, by the service's name,** `tetera_api_system::SERVICE`, `Tetera`, which P2.15's installer registers. PowerShell's `Restart-Service` asks it to stop the service, waits for the stop however long the server's graceful stop takes, then starts it. The server starts PowerShell, without a window, in a process group of its own and from Windows' system folder, and doesn't wait for it: PowerShell outlives the server it stops, as Windows doesn't end a process's children with it.
- **Only the service restarts itself.** The server asks `sc.exe queryex Tetera` which process the service runs as. Unless it is this one, restarting is unavailable, and says why: the server runs in a console, and the service isn't installed, is stopped, or runs as another process. The `actions` property says so beside the action, and a request for it is refused, a dry run's too. A definite answer is kept for the server's life; one `sc` couldn't give is asked again next time.

### The host's health in the `status` Thing

The status gains `host`, a list beside `devices`, and `extensions`. Each check of the host has a level, its reasons when it is less than healthy, what it last read, in words, and since when it has been as it is. The instrument's level is the worst of its devices', the host's checks' and the extensions'.

| Check | Read by | Degraded | Fault |
|---|---|---|---|
| `disk`, the data root's | `fsutil volume diskfree <data root>` | below 10 GiB free, or a twentieth; or it can't be read | below 1 GiB free, or a hundredth |
| `memory` | PowerShell: `Get-CimInstance Win32_OperatingSystem` | physical memory below a tenth free, or committed memory within a tenth of its limit; or it can't be read | below a thirtieth, of either |
| `gpu`, when CUDA is the backend | `nvidia-smi --query-gpu=temperature.gpu,memory.used,memory.total,name` | from 85 °C; memory 95 % in use | from 95 °C |

- **Tetera's thresholds,** ported. Windows adds committed memory: an allocation fails when the commit limit is reached, whatever memory is free, as the end-to-end tests' servers did on the GPU, ending without a word as they started short of commit (P1.10's notes).
- **Read every 30 s, on the host's clock,** by a thread of the `status` Thing, the first time as it starts, without holding the server's start. PowerShell takes most of a second to start, so the memory isn't read every second as Tetera's was. Each reading is due 30 s after the reader last woke, so one due before the last was told is taken at once: a test moves its manual clock as a reading is taken, and never waits for a time. After the PC sleeps, the system's clock wakes the reader once, at the time it woke.
- **`changed` says a change of a level or a reason, not of a reading alone.** The free space changes with every file written; the status says the newest reading whenever it is read.
- **A GPU `nvidia-smi` doesn't answer is healthy,** and says so, as Tetera's was: CUDA works without `nvidia-smi`.
- **The extensions** come from `Extensions::plan()`: degraded by each package this start refused or failed to load, by its ID, its version and why; healthy otherwise, with how many loaded. A host without `Extensions` among its services has no `extensions` in its status.
- **`TETERA_HOST_HEALTH=0`** leaves the host unread, and its checks out of the status, which says why in `host_unread`, as the log does when the Thing starts. Every server the tests start sets it, the kit's (P1.16) and the app's end-to-end tests' alike, the GPU's runs and Checkpoint A's baseline and soak included: their status would otherwise follow the laptop's memory while the gates build, and no test's verdict may depend on how loaded the machine is. The status's own tests read the host through the fake. Those servers' `[power] dry_run = true` too, so that no test can restart a service or power the laptop off (P0.01's notes, "P2.16's and P2.22's rows").

### Windows' programs

- **Each runs by its full path,** from `%SystemRoot%\System32`, and in it, as P1.18's `reg`: Windows leaves a killed server's children running, and a process keeps the folder it runs in from being removed. Its input is empty, it has no window, and it is given a time to end in, past which it is stopped.
- **`Programs` runs them,** through a `Runner`: Windows' own, `WindowsPrograms`, or a test's fake, `FakePrograms`, which records each command and answers in each program's own words, as the test sets them. A host with `Programs` among its services runs those. Every test of an action runs it through the fake, or as a dry run, and asserts the command it would have run.

## Consequences

- **Gains:**
  - a click can't reboot the PC: it takes a request and a confirmation within 30 s, and no hardware job may be running unless the request forces it;
  - the tests go through every step of every action, and nothing acts: the fake records the commands, and a dry-run server refuses to act even if its dry run were broken;
  - the service restarts itself with nothing installed beside it: no task, no rule, no failure action;
  - the status shows what would stop a long capture before it does: a disk filling, the memory or the commit running out, a GPU too hot.
- **Costs:**
  - the memory is read by PowerShell, which costs most of a second of a core every 30 s;
  - a client may not read a restart's outcome: the service stops within moments of the confirmation. The client sees the service go, then come back;
  - the tests' servers don't show the host's health, as it is the laptop's: they say it is unread. P2.18 tests its display with the status as a test says it;
  - every server runs `sc.exe` once as it starts, to know whether it is the service, the tests' too.
- **To watch:**
  - the restart from the installed service, at Checkpoint B's seventh step, with the owner's word;
  - if the server is ever put in a job object that kills its children, PowerShell needs `CREATE_BREAKAWAY_FROM_JOB`, or it dies with the server it restarts.

## Alternatives considered

- **`net stop Tetera && net start Tetera`:** `net` gives up waiting for a slow stop, and the start never comes.
- **`sc.exe stop`, then `sc.exe start`:** `sc` doesn't wait for the stop, and the start is refused while the service is stopping.
- **The Service Control Manager's failure actions,** the server exiting with an error to be started again: it needs P2.15's registration to set them, and counts each restart as a failure.
- **Reading the host through Windows' API,** with `windows-sys`: unsafe code, which this crate may not have.
- **Restarting the service from a console as well,** by the server starting itself again: the console's server would leave its console, and its log, behind.
- **The host's thresholds in the configuration:** nothing yet needs another; they are constants, named in the code.
