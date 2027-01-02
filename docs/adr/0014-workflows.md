# ADR-0014: Workflows

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.13
- **Amended:** 2026-12-22, by P0.01, for P0.14. `workflow::check` also calls `Settings::check_schema` (ADR-0011).
- **Amended:** 2026-12-31, by P4.11, for the extension API's 1.1.0. A workflow's category may be `process` too: one that makes a dataset from others, such as a stitch. It is last in `Category::ALL` ([ADR-0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md), decision 17).

## Context

A workflow drives the instrument from start to end: it moves the stage, sets the lights, takes frames and writes datasets. The OpenFlexure Microscope's captures, scans, autofocus and calibrations are each one.

The two attempts before this one each had a model of their own:
- **microscope's workflow Things** each had a display name, a description and settings with defaults and bounds. A scan ran the workflow chosen for it, and autofocus within it.
- **Tetera's extension workflows** (its ADR-0029) drove the instrument through a short list of JSON calls, the same for Rust and Python. They settled what a run's outcome is when it meets a cancel or a panic, and checked a run's parameters before it was queued.

M1's workflows are Rust crates in the server's process. M1's capture (P1.24) and the sample spiral scan (P1.29) are the first, and P1.09 makes each a Thing. They stand on the contracts beneath them:
- the HAL's devices and their waits (ADR-0008, ADR-0024);
- datasets and records (ADR-0010);
- settings and panels (ADR-0011);
- jobs and the instrument lock (ADR-0012).

`tetera-workflow-api` is a contract, at layer 1. It is frozen at `1.0.0-alpha.1`, as the others are (plan §7.5).

## Decision

### A workflow

- **A workflow is a trait,** `Workflow`:
  - `descriptor()`: what it is;
  - `settings()`: its `Settings`, with their migrations and check;
  - `check(&Values)`: its own check of a run's settings, beyond their schema's, such as two that must agree;
  - `run(&Context, Values) -> Result<JobResult>`: the run itself.
- **Its descriptor** has:
  - its ID. This is also its job's kind and its Thing's name, so it is a lower-case letter, then lower-case letters, digits and `_`, at most 48 characters;
  - its name and blurb, for people, as microscope's display name and description;
  - its category: capture, scan, calibration or focus;
  - its `LockUse`, exclusive unless it says otherwise;
  - its settings' `SettingsSchema`;
  - its `Panel`.
- **`workflow::check`** is what a registry calls (ADR-0013). It checks:
  - the descriptor's problems, each named. Among them is a panel that binds a property of its own Thing that isn't one of its settings;
  - that `settings()` reads by the schema its descriptor shows;
  - that there is a migration from each older version;
  - that its settings can be checked: `Settings::check_schema` refuses a JSON Schema outside the subset, or defaults that fail it (ADR-0011).
- **Its settings are kept for the owner `workflow.<id>`,** so that no device's or panel's settings share their place.

### A run

- **A run is a job** (ADR-0012). `run::job` turns a `Request` into a `JobSpec` and its `Work`:
  - the request names the workflow, the settings given, the project, the owner and an optional title;
  - the spec's kind is the workflow's ID, its title the request's or the workflow's name, and its `LockUse` the descriptor's.

  `submit` submits it to a `JobService`.
- **Its settings are checked before anything is queued,** as Tetera's were:
  1. the settings kept for the workflow, its defaults overlaid with what is kept, migrated;
  2. overlaid with those the request gives;
  3. checked as writing them would check them;
  4. then by the workflow's own `check`.

  A refusal is `InvalidArgument`, "`capture`'s settings: …", and no job is queued. The request's settings are for that run: they are not kept.
- **The context is a struct, `Context`, not a trait.** It wraps the job's `JobContext` and an `Instrument`:
  - the devices, by `Role`, as the HAL's traits;
  - a `FrameSource`, the preview, if there is one;
  - the store, the settings store, the workflows, and a `Log`.

  So the rules of a run within another, and of its outcome, are written once, here. A test fakes the instrument (`fake::FakeInstrument`), not the context.
- **What the context gives:**
  - the job's clock, cancel, progress, claim and project;
  - each device, `NotFound` "this instrument has no camera" if it has none;
  - `snap(timeout)`, the camera's own frame;
  - `latest_frame(since, timeout)`, the preview's;
  - `record(frame, place)`, a frame's `FrameRecord`;
  - `begin(spec)`, a dataset;
  - `hold(timeout)`, the lock;
  - `log`, `info` and `warn`;
  - `run(id, settings)`, another workflow.
- **Its waits follow ADR-0008:** each takes the job's cancel, on the job's clock. A cancel ends each as `Cancelled`, saying the job's reason, "cancelled by …".
- **A frame's record** is built from the devices as they are when it is made:
  - the camera's model and serial, and its configuration, without what the frame carries itself (exposure, gain, ROI and binning);
  - the stage's position;
  - the objective in place;
  - each light.

  So every workflow records alike (ADR-0010).
- **A dataset begun is the job's at once.** `begin` names the workflow in its spec, and records the dataset in the job's result before a frame is written. It records each artifact as it is attached. So a run that fails, or is cancelled, still names what it left, as ADR-0012 has it.
- **`FrameSource::latest(since, timeout, cancel)`** gives the newest frame whose exposure started at or after `since`. A frame there already comes at once. Its contract suite, `contract::all(make, net)`, takes its safety net as an argument, so a slow machine's run can give more time without the checks changing.

### A run within another

- **`Context::run(id, settings)` runs another workflow within the same job,** as a scan runs autofocus at each site:
  1. it finds the workflow in the instrument's workflows, `NotFound` if there is none;
  2. it refuses a workflow within itself, naming the chain: "`scan` can't run within itself: scan → autofocus → scan";
  3. it checks the settings as for a job;
  4. if the inner workflow is exclusive, it takes the lock again **with the job's claim**, which is reentrant, so at once (ADR-0012).
- **The inner run has the outer's job:** its cancel, its progress and its result's datasets. A cancel of the job reaches it in whatever it waits on, the lock among them.

### A run's outcome

These are Tetera's rules, adapted to a context in process, beside what a job's record makes of a result (ADR-0012):

- **A run told of its cancel that then says all is well counts as cancelled.** "Told" means it saw the cancel: through `is_cancelled` or `check`, or a wait of the context that ended `Cancelled`. A run that never looked, and returned well, has succeeded, as ADR-0012 has it.
- **A run that says it was cancelled, when it wasn't, has failed,** as `Internal`: "`scan` says it was cancelled, and it wasn't". It passed on a cancel that wasn't its own.
- **A panic fails its run,** as `Internal`: "`scan` panicked: …". A run within another gives its panic back to the outer run as an error, and the outer run goes on.
- **An inner run's cancel reaches the outer run.** An outer run that glosses over its inner run's `Cancelled`, and returns well, is still cancelled.

## Consequences

- **P1.09** makes a Thing of each registered workflow, named by its ID:
  - its settings are the Thing's properties, kept for `workflow.<id>`;
  - its panel is the Thing's `settings_ui`;
  - its `run` is an action that calls `submit`.

  P1.09 maps the job's events to the invocation, and a refusal of the settings to the action's error. It must keep Thing names apart: a workflow's ID such as `stage` would take a device's Thing's name, so it reserves those names, or refuses such a workflow.
- **A job's thread runs in the span it was submitted in** (P4.08, in `tetera-jobs`' `Jobs::submit`), so what a workflow logs reaches its run's invocation's log, which teta-wot fills with what is logged in the invocation's span.
- **P1.24**'s capture and burst use `snap`, `record` and `begin`. A burst cancelled half-way is kept, as incomplete, and named in its job's result.
- **The server** gives the `Instrument` its devices, made from the configuration (ADR-0013), the preview as its `FrameSource`, and a `Log` that writes to its log. P1.15's preview, on its frame bus, implements `FrameSource`, and passes `contract::all`.
- **A workflow that never looks for its cancel** runs to its end. Its job is cancelled only when it returns. That is the cost of running in process, as Tetera found for Rust.
- **The settings' check** writes them into a store that keeps nothing, as `tetera-ui-api` checks only as it writes. A public `Settings::check` there would replace it.

## Alternatives considered

- **A context as a trait,** faked in tests. Each implementation would carry its own copy of the rules of a run within another and of its outcome, and a fake could pass where the server's failed.
- **Tetera's JSON calls.** These are for code outside the process, through an ABI or a worker. A Rust workflow in the server needs no messages. M2 can map those calls onto the context.
- **A run within another as a job of its own.** It would wait for the lock its parent holds, for ever, and a cancel of the parent wouldn't reach it.
- **Keeping the settings a request gives.** A run with other settings would change those the app shows, as a side effect of running it.
- **A workflow's settings kept under its ID alone,** as `capture`. Its file would sit beside the devices' and the app's, which a workflow's ID could collide with.
