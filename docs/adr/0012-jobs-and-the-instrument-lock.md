# ADR-0012: Jobs and the instrument lock

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.12
- **Amended:** 2026-12-22, by P0.01, for P1.06 and P1.08. The work that uses the GPU keeps to its VRAM budget, not the job service: each user reserves one from `CudaBackend::budgets()`, and P1.08's engine grants a plan's values on the GPU from it. `JobSpec` has no field for a budget.

## Context

Long-running work drives the instrument: moves, calibrations, captures, autofocus, scans and sequences. Each is started, followed, cancelled, and looked up afterwards. Each must also be kept from colliding with the others: a move under a running scan spoils it. The OpenFlexure Microscope keeps its actions from colliding with one global lock, which some actions opt out of. microscope did the same through teta-wot's `GlobalLock`, enabled in its shipped configuration, with jogging, halting, downloads, stitching and saving from memory opting out.

Tetera's `tetera-jobs` (its ADR-0020) ran jobs differently: hardware jobs one at a time from a queue, and compute jobs on a pool sharing a VRAM budget. Its waits read `Instant::now`.

`tetera-job-api` is the contract, at layer 1. M1's job service (P1.06) implements it, and P1.09's workflow adapter, P1.17's device Things and P1.18's status use it. P0.13's workflow context wraps it. Like the HAL's, it is frozen at `1.0.0-alpha.1`, and a change after that costs a phase (plan §7.5).

## Decision

### A job

- **What is asked for** is a `JobSpec`:
  - its kind, a workflow's or an action's name, such as `smart_scan` or `stage.move_absolute`;
  - its title, for people;
  - its owner, the client or person it runs for, or `system`;
  - its `LockUse`.

  `JobSpec::check` names every problem, as ADR-0008's rule 3 does, and a service refuses a spec with problems, queueing nothing.
- **Its states** are queued, running, succeeded, failed and cancelled.
- **Its progress** is a fraction, a message, a phase, and items done of a total. Each is optional, and the job keeps it made sound: a fraction within 0 and 1, a total no less than the items done.
- **Its result** is the datasets and artifacts it made, a summary, and an output for its caller, such as autofocus's best z.
  - Datasets and artifacts are named by the UUIDs of `tetera-data-api`'s IDs, which serialise alike. This crate can't name their types, as layer 1 has no edge to `tetera-data-api`.
  - Work records each output as soon as it is made. So a job that fails, or is cancelled, still names what it left, as OpenFlexure keeps an unfinished scan.
- **Its events**, `JobEvent`, come in the order of its life: `Queued`; `Started`, unless it ended before it ran; any `Progress`, `Output` and `Cancelling`; and `Ended`, last.
- **One record of its life.** `Job::queued`, `start`, `apply`, `ask_to_cancel` and `end` are the only way a job's record changes, so every service records alike. In particular:
  - work that returns well has succeeded, even if it missed its cancel;
  - an error after a cancel was asked, or one of kind `Cancelled`, is a cancel;
  - a panic is a failure, of kind `Internal`.

### Cancellation

- **A `CancelToken` wraps `tetera-core`'s `Cancel`** with the `CancelReason` it was first cancelled for: `Requested { by }` or `Shutdown`. Its `as_cancel()` is passed to every wait that takes a `Cancel`: the clock's, a device's `wait`, the lock's `acquire`. So one cancel ends them all, and the reason reaches the job's record and its error.
- **Cancelling a queued job ends it at once, never run,** even while it waits for the lock. A running job is asked to stop, and ends when its work next checks. A job that has ended can't be cancelled (`InvalidArgument`); one asked already keeps its first reason.

### The instrument lock

- **One lock for the instrument,** `InstrumentLock`. Work holds it or opts out, by `LockUse`:

  | Exclusive | Opts out |
  |---|---|
  | Moves, homing, setting the origin | Jogging, halting |
  | Calibrations: camera–stage mapping, flats and darks | Downloads, the Gallery's reads |
  | Captures, bursts, autofocus | Stitching |
  | Scans, sequences | Saving a capture from memory |
  | Deleting all datasets | Stopping or restarting the server |

  So a jog or a halt can interrupt a move that holds the lock, as in microscope.
- **Reentrant by work.** Its holder is a `WorkId`: a job, or an action run outside any job, by its invocation's ID. The same work takes it again at once, as when a scan runs autofocus within its own job, and holds it until it has let go as often. This is teta-wot's reentrancy per root invocation, not per thread, since a job's work may use several threads.
- **Fair.** Waiters are served in the order they came. When the holder lets go, the first waiter holds the lock before the guard's drop returns. That hand-over is the point at which the suite makes its negative checks.
- **Waiting for it:**
  - `acquire(claim, timeout, cancel)` waits up to `timeout`, on the lock's own clock;
  - past its timeout, the error is **`Busy`, naming the holder:** the request is right, but other work must end first (ADR-0008's rule 2), and the API answers 409, as teta-wot's `GlobalLockBusyError` does. It is not `Timeout`, which is for work that took too long;
  - a zero timeout doesn't wait, as teta-wot's `try_acquire`;
  - a cancelled wait ends at once, as `Cancelled`, and leaves no trace. A token already cancelled wins, even over a free lock, as `Clock::wait_until`'s does.
- **Its status** shows who holds it, since when, how often, and who waits, in order. `LockEvent`s say each change of holder.
- **`FairLock`** is the implementation, in this crate, since it is small and on a `Clock` only. A waiter waits on the clock with a token of its own, which the hand-over cancels, and which the caller's cancel cancels too. So a `ManualClock` drives its timeouts, and no wait polls.

### The job service

`JobService` has `submit`, `get`, `list` (newest first, by a `JobQuery`), `cancel`, `wait(id, timeout, cancel)`, `subscribe` and `lock`. A job's `Work` is a closure given a `JobContext`: its ID and claim, its cancel token, `check` and `sleep` on the clock, `progress`, `dataset` and `artifact`, and `hold`, which takes the lock as the job. A service promises:

- **an exclusive job is queued until it holds the lock,** listed among its waiters meanwhile, and holds it while its work runs. An opt-out job takes no lock, but may `hold` it for a part of its run;
- **once a job is seen ended,** by `wait`, `get` or its `Ended` event, it holds the lock no more, and its `Ended` event has been sent;
- the cancels above.

Tetera's two queues become the lock: its hardware jobs are the exclusive ones, and its compute jobs opt out. Their VRAM budget is `tetera-compute`'s, at layer 2, and the work keeps to it, not the job service: each user reserves a budget from `CudaBackend::budgets()`, and P1.08's engine grants a plan's values on the GPU from it (`Options::within`), failing a run past it as busy. `JobSpec` has no field for a budget, and P1.06 found the service needs none (its notes).

### How this crate applies ADR-0008

- **Rule 1:** `wait(timeout, cancel)` and `acquire(claim, timeout, cancel)` take the shared pair: the timeout on the implementation's clock, and `tetera_core::Cancel`.
- **Rule 2:** error kinds as the HAL's: `InvalidArgument` for a bad spec or an ended job's cancel, `NotFound` for no such job, `Busy` for the lock held and a service stopping, and `Timeout` and `Cancelled` from the waits.
- **Rule 3:** `JobSpec::problems` and `check`, each problem as `<field>: <why>`, joined by `; `. A list of strings, not `Problem`s: no form marks a spec's fields.
- **Rule 4:** events that mark a moment carry `at: Timestamp`. A job's record keeps `UtcTime`s, which outlive the process.
- **Rule 5:** serde and `JsonSchema` for every type, enums `snake_case`, tagged by `kind`, `event` or `type`.
- **Rule 6:** `FakeJobService::new(clock)`, all its time from its clock. It has no `inject`: a job service is not a device. `stop()` is its fault on demand, and `with_lock` takes a flawed lock.
- **Rule 7:** `contract::all(make)`, with `contract::lock::all` and `contract::jobs::all` and their named checks, each panicking with what went wrong, each with an implementation flawed on purpose that fails it. Suites run on a `SystemClock`. No check sleeps a set time, and negative checks are made at the points promised above.

## Consequences

- **P1.06** implements `JobService` with its history in SQLite, uses `FairLock` or its own, and passes `contract::all`. It ports Tetera's history and its restart: jobs running at a stop are marked failed.
- **P1.09** runs each workflow's `run` as a job, mapping its events to the action's invocation, `Busy` to 409, and a workflow's `LockUse` to its job's. Actions outside a job take the lock with `Claim::action` and a short timeout, as teta-wot's 50 ms.
- **P1.17** takes the lock for moves, and not for jogs or halts. **P1.18**'s status shows `lock().status()` and the active jobs.
- **P0.13**'s workflow context wraps `JobContext`. Running another workflow within a job keeps the job's claim, so its lock is taken again at once.
- **`tetera-core`'s `Cancel` has no reason,** so the reason lives in `CancelToken`, here. Should other crates need one, a later change to core could carry it.
- **The suite's checks wait up to 10 s** before they fail, so a lock flawed in its waits fails its test in 10 s.

## Alternatives considered

- **teta-wot's lock as it is,** waking every waiter to race for it. Rejected: queued scans would run in no set order, a waiter could starve, and a check that "B waits still" would have no point to be made at.
- **`Timeout` past a lock's timeout.** Rejected, above: the API's answer is 409, as teta-wot's.
- **Tetera's hardware queue and compute pool.** Replaced by the lock, which also covers actions outside jobs. Ordering by queue would leave a move action free to collide with a hardware job.
- **A lock per device,** the stage's and the camera's. Rejected for now: OpenFlexure has one, and a scan needs both. Finer locks would be a later ADR.
- **Reentrancy per thread.** Rejected: a job's work may run on several threads, and a child invocation on another.
- **A result as free JSON only,** as Tetera's. Kept as `output`, beside typed datasets and artifacts, which the Gallery and a cancelled scan need.
