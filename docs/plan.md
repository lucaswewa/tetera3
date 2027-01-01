# Tetera3: the plan

A draft for the owner's review, revised on 2026-12-21 after the owner's first review, then with the owner's answers to Q1, Q2, Q8, Q11, Q12 and Q15. It sets out the architecture, the crates, how several agents work at once, and every milestone's phases. The detailed phase specs for the first two milestones are in [phases/m0.md](phases/m0.md) and [phases/m1.md](phases/m1.md). Each later milestone's specs are written at its kickoff, from its table here and from what the milestone before it found.

Read [goal.md](goal.md) and [lessons-learned.md](lessons-learned.md) first: this plan follows from them.

## Contents

1. [The goal](#1-the-goal)
2. [Principles](#2-principles)
3. [The machine](#3-the-machine)
4. [Architecture](#4-architecture)
5. [Porting](#5-porting)
6. [How work is delivered](#6-how-work-is-delivered)
7. [Working in parallel](#7-working-in-parallel)
8. [The milestones](#8-the-milestones)
9. [The OpenFlexure feature map](#9-the-openflexure-feature-map)
10. [Risks](#10-risks)
11. [Open questions](#11-open-questions)

## 1. The goal

The build spec is [goal.md](goal.md), the owner's, revised on 2026-12-21: three makes of camera (the Tucsen MIChrome 20, and Basler and Allied Vision on their SDKs' simulated cameras), and Windows only, on one machine: this laptop. On 2026-12-27 the owner put an Allied Vision camera, an Alvium 1800 U-507m, in the MIChrome 20's place for M2 (P2.26). The owner's decisions in [lessons-learned.md](lessons-learned.md#decided-for-tetera3) shape how it is built:

- **extensibility first:** Tetera's own devices, nodes, workflows and panels plug in through the same extension API that third parties use;
- **the HAL and the simulated camera and stage first,** then the real devices;
- **the OpenFlexure Microscope's basic features and experience,** built independently of its GPL code;
- **Windows 11 only,** with CUDA;
- **a process built for parallel work:** phases tied to crates, interfaces frozen first, several agents at once.

The product is called Tetera; `tetera3` is the repository.

## 2. Principles

1. **Everything plugs in.** The host knows registries, not features. The simulator, the drivers, the stock nodes, capture, autofocus and scanning are all registered through `tetera-ext-api`, exactly as an extension's would be.
2. **Interfaces before implementations.** The traits that phases build against are written, reviewed and frozen in phases of their own. Implementations then proceed in parallel.
3. **One phase owns its files.** A phase changes only the crates or folders assigned to it, so phases that don't depend on each other can't collide.
4. **The simulator is a real device.** It implements the HAL and passes the same contract suites a driver must pass, with real faults: backlash, travel limits, a tilted focal plane, noise, dropped frames, unplugging.
5. **Behaviour first, then the screen.** Each feature's server half and app half are planned together, and the OpenFlexure Microscope's interaction model is the reference for both.
6. **Time comes from an injectable clock.** No test asserts how long something took; budgets live in the performance suite.
7. **Look at the pages.** Screenshot baselines and accessibility checks from the first page.
8. **The owner's demo closes each milestone.** The next milestone starts after the owner has run its checkpoint.

## 3. The machine

Everything runs on this laptop, which is also the instrument. The owner moves the MIChrome 20 from the instrument PC to it, and later the stage (Q1). The instrument PC that Tetera used (i9-12900, 64 GB, RTX A2000 12 GB) is no longer part of the plan.

| | This laptop |
|---|---|
| CPU, memory | Intel i7-12700H (14 cores, 20 threads), 16 GB |
| GPU | RTX 3070 Ti Laptop, 8 GB |
| Disks | C: 188 GB free; D: 923 GB free |
| Toolchain | Rust 1.100 (MSVC), Visual Studio 2026 Community with C++ (CMake inside it, not on the path), CUDA 13.5, Node. NASM since M1, for libjpeg-turbo (P1.05); Python 3.13 and uv since M2, for Python extensions, by the owner's word on 2026-12-24 (P2.11). The doctor (P0.07) lists what is missing |
| Devices | The MIChrome 20 on USB 3, with Tucsen's Windows SDK, once the owner moves it here. An Allied Vision Alvium 1800 U-507m on USB 3 from 2026-12-27, in the MIChrome 20's place for M2 (P2.26). The grblHAL stage later (Q2), with grblHAL's simulator in its place until then |
| Stand-ins | Basler: pylon's camera emulator. Allied Vision: Vimba X's camera simulator (its Camera Simulator TL). The stage: grblHAL's own simulator, until the stage is connected (Q2, Q11) |

Every driver is built and tested against a stand-in first: recorded sessions for Tucsen's SDK, pylon's emulator, Vimba X's simulator, and grblHAL's simulator. The MIChrome 20 is checked on itself once it is attached; the stage once it is connected; the Alvium, the first real Allied Vision camera, in M2 (P2.26, Q11).

**Where,** in the phase tables: **L** runs on the laptop at any time; **H** needs its device connected (the MIChrome 20, or the Alvium for P2.26), and its measurements run with no other agent building (§7.4).

## 4. Architecture

### 4.1 The shape

```
                         Browser: the Vue 3 app (OpenFlexure's layout)
                                         │  HTTP · SSE · WebSocket · MJPEG
 L6  tools ─ tetera-client · tetera-testkit · tetera-kit · xtask
 L5  tetera-server ─ the Windows service: configuration, assembly, logs
 L4  tetera-api-* ─ Things (teta-wot): devices · media · data · system · sim · ext
 L3  what fills the registries ─ first-party providers: nodes-stock · nodes-isp · wf-capture · wf-autofocus · wf-calibration · wf-scan · wf-sequence · stitch
                                 third-party, from M2: ext-host (packages) · ext-sdk
 L2  implementations ─ compute · imaging · jpeg · jobs · store · pipeline · acquire · calibration · shm · ext-abi · ext-python
     devices ─ sim-stage · sim-sample · sim-camera · tucsen · genicam · pylon · vimba · grbl
 L1  contracts ─ hal · node-api · data-api · ui-api · job-api · workflow-api · ext-api
 L0  tetera-core ─ units, geometry, IDs, errors, the clock, frames
```

A crate may depend only on crates in lower layers, plus the edges within a layer that `xtask/layers.toml` allows (ADR-0004). Only the `tetera-api-*` crates and the server depend on teta-wot.

### 4.2 The extension API is the host's only door

`tetera-ext-api` holds a `Registrar` with one registry for each kind of thing that plugs in:

| Registry | What registers | First-party providers | Third-party, from M2 |
|---|---|---|---|
| Devices | A device kind: its configuration schema, its settings panel, and a factory giving an `Arc<dyn Camera>`, `Stage` or `Illumination` | `sim-*`, `tucsen`, `pylon`, `vimba`, `grbl` | Rust DLLs |
| Nodes | Processing nodes: descriptor, ports, parameters, CPU and GPU steps | `nodes-stock`, `nodes-isp` | Rust DLLs, Python |
| Workflows | Programs that drive the instrument: settings schema, panel, run | `wf-capture`, `wf-autofocus`, `wf-calibration`, `wf-scan`, `wf-sequence`, `stitch` | Rust DLLs, Python |
| Panels | Server-described UI: forms and actions for the app | Every device and workflow | Rust DLLs, Python |
| Card types | How the Gallery shows a kind of dataset | Captures, scans, stacks, sequences | Rust DLLs, Python |

- **The server builds a `Registrar`,** calls each first-party crate's `register`, then loads installed packages into the same registries.
- **The API crates expose what the registries hold** as Things. A workflow registered by anyone becomes a Thing with its settings and its panel, and appears in the app's Slide Scan choices without a change to the app. This is how OpenFlexure's workflow Things (`snake_workflow`, `histo_scan_workflow`) and its server-described settings appear, and how microscope did it (ADR-0024).
- **A first-party provider may use implementation crates** (compute, imaging) for its own work, but plugs into the host only through `tetera-ext-api`.
- **The API is versioned** (semver: `1.0.0-alpha` until M2's close, then `1.0.0`, frozen for every 1.x by P2.23, [ADR-0035](adr/0035-the-extension-api-1-0.md): a 1.x adds, as `1.1.0` did in M4 ([ADR-0047](adr/0047-artifacts-in-parts-and-the-extension-api-at-1-1.md)), and a change that would break an extension waits for 2.0), and extension authors depend on `tetera-ext-api` alone, which re-exports the other contracts.

### 4.3 The HAL and its devices

`tetera-hal` has one trait for each kind of device: `Camera`, `Stage`, `Illumination`, and `ObjectiveTurret` (a manual turret in M1). Each has:

- **capabilities, then configuration,** checked by one shared function that says exactly what is wrong (Tetera ADR-0013);
- **frames owned by the driver and shared, never borrowed,** handed to a `FrameSink`, with dropped frames counted and reported;
- **moves that start and return,** with `wait` and `halt` from any thread, and grblHAL-like states (idle, moving, jogging, homing, alarm);
- **events** on a channel per subscriber;
- **a contract suite** every implementation must pass, with a flawed device for each check, so a check that stops checking is caught;
- **fakes with faults on demand.**

The devices:

| Crate | Device | How | Notes |
|---|---|---|---|
| `tetera-sim-stage` | Simulated XYZ stage | Motion profiles on the clock; backlash, travel limits, homing, alarms | Ported from Tetera and microscope |
| `tetera-sim-sample` | Simulated specimens | H&E tissue and simpler specimens, CPU and GPU, with ground truth | Ported |
| `tetera-sim-camera` | Simulated camera | Draws the specimen under the stage: optics, defocus, a tilted focal plane, illumination, a Bayer sensor, noise | Ported |
| `tetera-tucsen` | Tucsen MIChrome 20 | TUCam's Windows DLL, loaded at run time | Ported from Tetera, loader rewritten for Windows |
| `tetera-genicam` | Any GenICam camera | One camera core over a small `GenicamSdk` trait: features by name, choices, commands, grabbing | Ported from microscope's `SdkCamera` (ADR-0044) |
| `tetera-pylon` | Basler cameras | pylon's C API (`PylonC_v10.dll`), behind `GenicamSdk` | Ported from microscope; built and tested on pylon's camera emulator |
| `tetera-vimba` | Allied Vision cameras | Vimba X's C API (`VmbC.dll`), behind `GenicamSdk` | New, as microscope had the loader only; built and tested on Vimba X's camera simulator |
| `tetera-grbl` | grblHAL XYZ stage | grblHAL's line protocol and real-time commands, over a serial port, or over TCP to grblHAL's simulator | New; built and tested on grblHAL's simulator until the stage is connected |

### 4.4 Things, and the OpenFlexure names

The `tetera-api-*` crates mirror the OpenFlexure Microscope's Thing and affordance names, as microscope did (its ADR-0007), so the API is familiar to OpenFlexure users without promising compatibility:

| Crate | Things |
|---|---|
| `tetera-api-core` | Conventions, errors, the adapters that turn registered workflows and panels into Things, OpenAPI and Thing Descriptions |
| `tetera-api-devices` | `camera`, `stage`, `illumination`, `objective` |
| `tetera-api-media` | `preview` streams (`mjpeg_stream`, `lores_mjpeg_stream`, a WebSocket stream), frames, thumbnails, and from M4 the scans' live mosaics |
| `tetera-api-data` | `gallery`, datasets, downloads, and from M4 an artifact's parts, as a deep-zoom pyramid's tiles |
| `tetera-api-system` | `system`, `status`, `settings`, `logs`, `power` |
| `tetera-api-sim` | `simulation`: specimens, faults, ground truth |
| `tetera-api-ext` | `extensions`: installed packages, from M2 |
| (generated) | One Thing per registered workflow: `capture`, `autofocus`, `camera_stage_mapping`, `snake_workflow`, `histo_scan_workflow`, `stitch`, `sequence`, and any extension's |

### 4.5 The app

Vue 3, TypeScript, Vite, Pinia, Vue Router, reka-ui, Material Symbols, Vitest and Playwright, as goal.md asks.

- **The rail,** after OpenFlexure's (Q12, decided): View, Control, Slide Scan, Sequence, Gallery and Workspace at the top; Settings, Logging, About and Power below; the status indicator at the foot.
- **A prominent live image,** compact controls, light and dark themes that follow the system, and keyboard paths for everything.
- **Folders:**

  | Folder | What |
  |---|---|
  | `web/src/app` | The shell, rail, router and shortcuts |
  | `web/src/theme`, `web/src/ui` | Tokens and themes; components on reka-ui |
  | `web/src/api` | Transports (Thing Descriptions, SSE, MJPEG and WebSocket readers, invocations) and the types generated from the server's OpenAPI document |
  | `web/src/server-ui` | Renderers for server-described panels |
  | `web/src/features/<feature>` | One folder per feature, each owned by one phase |
  | `web/src/views` | One route view per tab, each a thin file owned by its feature's phase |

- **The generated types are not committed.** `npm run gen` writes them from `tetera-server --emit-api`, and the gates run it, so parallel phases never conflict over them.

### 4.6 Platform, time and data

- **Windows 11, x86_64, MSVC only.** Paths never assume `/`; the server is long-path aware; data and configuration live in `C:\ProgramData\Tetera` by default; the repository uses LF line endings.
- **The clock:** `tetera-core`'s `Clock` trait gives the monotonic time, UTC and waiting until a time. It has the system's clock (`Instant`, on QueryPerformanceCounter, and `SystemTime`) and a manual clock for tests and the simulator. `xtask` refuses direct calls to `Instant::now` and `SystemTime::now` outside `tetera-core`.
- **Datasets:** OME-Zarr v3 with `metadata.json`, a thumbnail and a SQLite index (Q6). Raw frames keep the camera's 8 or 16 bits, as the camera gave them.
- **Unsafe code** only in `tetera-compute`, `tetera-tucsen`, `tetera-pylon`, `tetera-vimba`, `tetera-shm` and `tetera-ext-abi`, each block with a `SAFETY:` comment.
- **Ports:** the service on 5000, as OpenFlexure's (Q15, decided); manual checks on 5001–5009; Vite on 5080. Tests take a port the system picks.

## 5. Porting

| Source | What | Notes |
|---|---|---|
| Tetera, `D:\repos\Tetera` at `407aeb6` (2026-12-20) | Core types, the frame model, the HAL, the simulator, compute and imaging, the pipeline, jobs, the store, acquisition, the Tucsen driver, the extension ABI and the Python worker, the app's tokens and components | Rework what assumed WSL: `/dev/shm`, Unix sockets, journald, systemd, `.so` |
| microscope, `D:\repos\microscope` at its `main` | OpenFlexure-inspired workflows and their specs, Things and names, the client transports, server-described UI, the simulator's specimens and faults, pylon and Vimba X loading, the GenICam camera core | Already Windows-native |
| teta-wot, `D:\repos\teta-wot` at `v0.2.0`, the version the workspace depends on | The Web of Things runtime's pieces a lower crate needs, such as its global lock, which P0.12 ported | Only the `tetera-api-*` crates and the server depend on it; other crates port from it (the owner's word, 2026-12-21) |
| OpenFlexure Microscope | **Nothing.** Behaviour only, from specs in our own words | GPL-3.0 (lessons-learned, principle 3) |

- **Port what a phase needs,** bring its tests, adapt it to this plan, and list each file's source in the phase's notes.
- **Not ported:** Tetera's `xtask`, its WSL-only code, and its estimate and notes process.
- **Licences:** Tetera, microscope and teta-wot are MIT and the owner's, and Tetera3 is MIT too, by the owner's choice on 2026-12-21 (`LICENSE`). Third-party notices carry over with the dependencies that need them, in `THIRD_PARTY_NOTICES.md`: libjpeg-turbo's first, for P1.05's JPEG (Q3).

## 6. How work is delivered

### 6.1 Milestones, waves and phases

- **A milestone** ends in a checkpoint the owner runs. It starts with a kickoff phase, `Pn.00`, that writes its specs, creates its crates' skeletons and wiring, and assigns ownership.
  - For M0's rest, M1 and M2, by the owner's word on 2026-12-21, for M3, by the owner's word on 2026-12-28, and for M4, by the owner's word on 2026-12-31, the orchestrator runs each checkpoint's demo script and records what it saw in the milestone's notes. Within an approval it goes on into the next milestone; where an approval ends, as M2's and M3's did, the next milestone waits for the owner's word. The owner runs the checkpoints later, and what they find comes back as fixes.
- **A wave** is the set of phases whose dependencies have all merged. Every phase in a wave can run at once.
- **A phase** is one pull request on one branch, owning a fixed set of paths. Its size class bounds it: **S** up to 1,500 changed lines, **M** up to 3,000, **L** up to 5,000, counting code and tests but not generated or lock files. A phase that outgrows its class by half, past 7,500 for an L, is split before its pull request, unless the owner allows it whole. Under the standing approval (Q8), the orchestrator allows a phase whole up to 7,500 lines, and splits one only past that.
  - The owner recalibrated the classes on 2026-12-21, after M0's wave 2. Under the old ones, 800, 1,600 and 2,500 lines with a split past 3,750, the owner allowed P0.02, P0.03, P0.08, P0.08b and P0.09 whole.
- **Sizing a phase by what similar phases landed at,** not by its port alone:
  - **A port** lands at about 1.1 times its source's lines, tests included. Wave 1 measured it: P0.02 ported 3,881 lines and landed at 4,187; P0.07 ported 1,087 and landed at 1,192.
  - **A contract phase** also writes what its sources lacked: the fakes, the suites, a device flawed on purpose for every check, and the property tests. Wave 2's six contract crates landed at 1.3 to 3.4 times their specs' estimates, and all between 3,600 and 5,300 lines: P0.08 at 3,886, P0.08b at 5,010, P0.09 at 5,267, P0.10 at 3,623, P0.11 at 3,706 and P0.12 at 3,686.
  - **M1's wave 1,** sized this way, landed at 1.2 times its estimates in all, from 0.7 times (P1.09) to 2.4 times (P1.02), and no phase passed 7,500 ([m1.md's sizes](phases/m1.md#sizes)).
  - A phase whose estimate passes 7,500 is split in its spec, before it starts, as the HAL was into P0.08 and P0.08b. Each kickoff sizes its milestone's phases this way.

### 6.2 What each phase delivers

- The code and its tests, in the paths it owns.
- Its notes, `docs/notes/<id>.md`: what was built, how to try it, what was ported from where, deviations, and what is left. **Spec-first phases**, which implement OpenFlexure behaviour, open their notes with the behaviour in our own words before any code.
- Its ADR, where the plan assigns one.
- The phase gate's summary in its pull request.

### 6.3 Branches and approvals

- Branch `p/<id>-short-name` (for example `p/1.13-sim-camera`), title `P1.13: <title>`.
- **The owner merges every pull request.** Agents never push to `main` and never tag. Pushing branches and opening pull requests needs the owner's word, or a standing approval for a wave (Q8).

### 6.4 Gates

All local, with no GitHub CI.

| Gate | When | What |
|---|---|---|
| `cargo xtask gate quick` | Before each commit | Formatting, clippy with warnings as errors, layers, the clock rule, the changed crates' unit tests. Under 2 minutes warm |
| `cargo xtask gate pr` | Before each pull request | Ownership (§7.2), the changed crates and their dependents' tests, contract suites, the app's unit and end-to-end tests and screenshots, the generated types against the server, licences and advisories, examples' smoke runs |
| `cargo xtask gate hw` | Hardware phases, with the device connected | The driver's contract suite on the device, and its rate checks |
| `cargo xtask gate milestone` | At a checkpoint | Everything on a fresh clone, mutants on code that detects, supervises or recovers, the performance suite and a one-hour soak with the camera connected |

Gates remove their own copies when they finish.

### 6.5 Tests

- Tests wait for a condition, never for a fixed time. Each gets its own server, data root and port, through `tetera-testkit`.
- No wall-clock duration is asserted outside `cargo xtask perf`.
- Every detector, supervisor and recovery path is broken on purpose once, to see a test catch it.
- Tests run on the defaults too, not only on samples chosen to make them quick.
- The app's pages have screenshot baselines in both themes, and axe runs on every route and dialog.

### 6.6 Decision records

In `docs/adr/`, numbered from 0001, each number assigned to its phase in the specs, so parallel phases never take the same one. ADRs only for decisions that are hard to undo.

## 7. Working in parallel

### 7.1 How a wave runs

One Claude Code session in the desktop app is the **orchestrator**, and each phase runs in a **session of its own** (decided 2026-12-21). For each wave:

1. The orchestrator pulls `main` and lists the phases whose dependencies have merged, up to the concurrency limit (§7.4).
2. For each, it starts a session with a fresh context, in a git worktree of its own cut from `main`, on the phase's branch. Its brief is short, because `CLAUDE.md` holds the rules and the spec holds the rest: build the phase as its spec says, pass `gate quick` and `gate pr`, write the notes, commit on the branch, and never push.
3. Each session builds its phase. The owner can open any of them to watch or steer it. A session that needs a decision asks the orchestrator and ends its turn: a message reaches a session only between its turns, so one that waits inside a turn never hears the answer.
4. When a session finishes, the orchestrator is notified. It reviews the branch against its spec and its ownership, with a subagent for an independent read where that helps, and runs `gate pr` in its worktree. Then, with the owner's word or a standing approval (Q8), it pushes the branch and opens the pull request with `gh`.
5. The owner reviews and merges, in any order within the wave, or tells the orchestrator to merge. Under the standing approval for M0's rest and M1 to M4 (Q8), the orchestrator merges each pull request itself, one at a time, as `CLAUDE.md`'s "Commits and pull requests" says, and then archives its session.
6. As phases merge, the orchestrator pulls `main` and starts the phases they unblock, without waiting for the whole wave.

Hardware phases (H) run on this laptop with the device connected (Q1), one at a time. The MIChrome 20 isn't attached for now, so its phases, P0.04, P2.01 and P2.02, wait until it is (the owner's word, 2026-12-21). The Alvium 1800 U-507m, attached on 2026-12-27, takes its place in M2 (P2.26).

### 7.2 Ownership

`docs/phases/owners.toml` maps each phase to the paths it owns, written at its milestone's kickoff. `gate pr` checks that a branch changes only its phase's paths, plus its notes and `Cargo.lock`. Anything else a phase finds it needs becomes a note for the orchestrator, not an edit.

### 7.3 Shared files

The files many phases would otherwise touch are settled at each kickoff:

| File | Rule |
|---|---|
| Root `Cargo.toml` | Members by glob (`crates/*`, `xtask`, and from P1.00 `extensions/*/*`). The kickoff adds the milestone's dependencies to `[workspace.dependencies]`, each checked for age and licence. A phase that needs another adds it to its own crate's `Cargo.toml` and says so; the next kickoff moves it |
| `Cargo.lock` | On a conflict, take `main`'s and build again |
| `xtask`'s layer table | Rows for every crate of the milestone, at the kickoff |
| A crate that several phases share | The kickoff declares its modules, each one empty, and each phase owns only its module's folder. `tetera-compute`'s kernels, `tetera-stitch` and `tetera-nodes-isp` are examples |
| `tetera-server`'s assembly | Written at the kickoff: it calls every crate's `register` or `things` entry point, which the kickoff creates as stubs. Phases fill their own entry points and never edit the assembly |
| `web/package.json` | Dependencies at the kickoff, as for Cargo |
| The router and the rail | Every tab's route at P1.11, each pointing at its view file; feature phases change only their own view |
| Generated types | Not committed (§4.5) |
| Notes and ADR indexes | Updated at each checkpoint, not by phases |
| `docs/hardware/` | One file per device |

### 7.4 Concurrency

- **On the laptop:** up to four phase sessions at once, each with its own worktree and target folder on D: (Q14).
  - Each builds with `CARGO_BUILD_JOBS=4`, or `2` while the doctor shows under 4 GB of memory free.
  - No session puts off a build to wait for memory. In M0's wave 2 the laptop sat at 2.5 to 3.2 GB free with nothing building, and four sessions built side by side at 2 jobs.
  - Once a phase's pull request has merged, the orchestrator offers to archive its session, which frees its memory.
- **Cold builds:** each worktree builds its dependencies from scratch. From M1, whose dependencies are heavy, a compiler cache (sccache) shared by every worktree cuts that; the doctor checks for it. The orchestrator installed sccache 0.22.0 on 2026-12-21 and set `RUSTC_WRAPPER=sccache` for the user. A session started before a tool was installed doesn't see it until the Claude app restarts, as the app keeps the environment it started with.
- **Hardware:** one H phase at a time. Before it measures rates or runs `gate hw`, the orchestrator lets the running builds finish and starts nothing new until it is done, so builds neither disturb the measurement nor take the memory the camera's buffers need.
- **The stand-ins** are ordinary L phases. Tests that open an SDK's simulated camera, or grblHAL's simulator, run one at a time if P0.05 or P0.06 finds that they can't be shared.

### 7.5 Changing a frozen interface

A contract crate (L1) changes only in a phase of its own, run while no phase that uses it is in progress. It bumps the API's version, updates every implementation and caller in the same pull request, and is the one kind of phase allowed to touch other phases' paths. Its row in `owners.toml` says `contract = true`, and `gate pr`'s ownership check then lets it change any file a phase owns, but no notes but its own (P0.01's notes, from P2.23).

`tetera-core`, at layer 0, is frozen with the contracts, as extensions build against it through `tetera_ext_api::core`. The orchestrator decided this on 2026-12-22, at P0.14's freeze. It changes under this rule too, and since every phase uses it, such a phase runs between waves. Until then, a phase that needs something new in `tetera-core` keeps it in its own crate, and says so in its notes.

## 8. The milestones

| Milestone | Goal | Phases | Most at once | Checkpoint, where |
|---|---|---|---|---|
| **M0** Foundations and contracts | The workspace and gates; every interface frozen; the SDKs and stand-ins measured | 15 | 6 | 0: the doctor, the gates, the measurements, the frozen APIs, the app's components. Without the camera, which isn't attached yet: its measurements join once it is (P0.04) |
| **M1** The virtual microscope | OpenFlexure's View, Control, Gallery, Settings, Logging and About on the simulator, through the extension API | 31 | 12 | A: live view, jogging, capture, the Gallery. On the simulator |
| **M2** Real devices, extensions and the service | The four drivers; Rust and Python extensions, and devices from libraries; the Windows service and the lab's network | 31 | 10 | B: Basler's and Allied Vision's simulated cameras live, and the Alvium, a real camera; the stage jogged on grblHAL's simulator; packages installed, with a library's camera live and a Python node in the live view; the lab's network with a token; the service at boot. The MIChrome 20 joins once it is attached (P2.01, P2.02) |
| **M3** Calibration and focus | Camera–stage mapping, autofocus, camera and stage calibration, darks and flats, the ISP; the wizard, and Settings' calibrations | 14 | 4 | C: calibrated from the wizard; double-click to move; autofocus; each calibration again from Settings. On the simulator and on grblHAL's, and the camera's own calibration on the Alvium, with the owner's word; everything again once the stage is connected |
| **M4** Slide scanning, stitching and sequences | OpenFlexure's Slide Scan and Sequence tabs; stitching to deep zoom | 13 | 4 | D: a histo scan stitched and viewed in deep zoom; a timelapse. On the simulator and on grblHAL's, and on the instrument once the stage is connected |
| **M5** Analysis and the Workspace | The goal's extension nodes and workflows; the Workspace | 11 | 8 | E: a z-stack to depth and 3D; nuclei counted; a report. With the camera |
| **M6** Release 1.0 | Installer, performance, a 24-hour soak, the user's guide | 6 | 3 | Release. With the camera and the stage |

In the tables below, **Wave** counts from the milestone's kickoff (wave 0), **Where** is L or H as §3 gives them, and **Spec** marks spec-first phases.

### M0: Foundations and contracts

Detailed specs: [phases/m0.md](phases/m0.md).

```mermaid
graph LR
  P001[P0.01 workspace] --> P002[P0.02 core] & P003[P0.03 web design system] & P004[P0.04 Tucsen spike] & P005[P0.05 GenICam spike] & P006[P0.06 grblHAL spike] & P007[P0.07 doctor]
  P002 --> P008[P0.08 HAL: camera] & P008b[P0.08b HAL: stage, light, objective] & P009[P0.09 node API] & P010[P0.10 data API] & P011[P0.11 UI API] & P012[P0.12 job API]
  P008 & P008b & P009 & P010 & P011 & P012 --> P013[P0.13 workflow and ext API]
  P005 & P006 & P013 --> P014[P0.14 HAL review, Checkpoint 0]
```

P0.04 waits for the MIChrome 20 to be attached (the owner's word, 2026-12-21), and runs before P2.01 at the latest. P0.14 and Checkpoint 0 go ahead without it, and what it finds reaches the HAL through §7.5.

| ID | Phase | Owns | Needs | Size | Wave | Where |
|---|---|---|---|---|---|---|
| P0.01 | The workspace, its rules and its gates | Root files, `xtask/`, crate skeletons, `CLAUDE.md`, ADRs 0001–0004 | — | L | 0 | L |
| P0.02 | Core types, the clock and frames | `tetera-core` | P0.01 | L | 1 | L |
| P0.03 | The app's workspace and design system | `web/` set-up, `web/src/theme`, `web/src/ui` | P0.01 | L | 1 | L |
| P0.04 | Spike: the MIChrome 20 on Tucsen's Windows SDK | `spikes/tucsen-probe`, `docs/hardware/{tucsen,host}.md` | P0.01, and the camera attached | M | When the camera is attached | H |
| P0.05 | Spike: pylon and Vimba X, on their simulated cameras | `spikes/genicam-probe`, `docs/hardware/{basler,allied-vision}.md` | P0.01 | M | 1 | L |
| P0.06 | Spike: grblHAL, on its simulator | `spikes/grbl-probe`, `docs/hardware/grblhal.md` | P0.01 | S | 1 | L |
| P0.07 | The doctor | `xtask/src/doctor/` | P0.01 | S | 1 | L |
| P0.08 | The HAL: the camera | `tetera-hal`'s camera, `docs/hal-walkthrough/camera.md` | P0.02 | L | 2 | L |
| P0.08b | The HAL: the stage, illumination and objective | `tetera-hal`'s other devices, `docs/hal-walkthrough/stage.md` | P0.02 | L | 2 | L |
| P0.09 | Nodes, ports and recipes | `tetera-node-api` | P0.02 | L | 2 | L |
| P0.10 | Datasets and the Gallery's model | `tetera-data-api` | P0.02 | L | 2 | L |
| P0.11 | Server-described UI and settings | `tetera-ui-api` | P0.02 | L | 2 | L |
| P0.12 | Jobs and the instrument lock | `tetera-job-api` | P0.02 | L | 2 | L |
| P0.13 | Workflows and the extension API | `tetera-workflow-api`, `tetera-ext-api` | P0.08, P0.08b, P0.09–P0.12 | L | 3 | L |
| P0.14 | The HAL against the spikes, and Checkpoint 0 | `tetera-hal` (amendments), `docs/hardware/README.md`, M0's indexes | P0.05, P0.06, P0.13 | M | 4 | L |

### M1: The virtual microscope

Detailed specs: [phases/m1.md](phases/m1.md).

```mermaid
graph LR
  K[P1.00 kickoff] --> W1[Wave 1: P1.01 sim stage · P1.02 sim sample · P1.03 compute · P1.04 imaging · P1.05 JPEG · P1.06 jobs · P1.07 store · P1.09 API core · P1.10 app client · P1.11 shell · P1.12 server UI · P1.16 test kit]
  W1 --> W2[Wave 2: P1.08 pipeline · P1.13 sim camera · P1.17 device Things · P1.18 system Things · P1.19 data Things · P1.20 View tab]
  W2 --> W3[Wave 3: P1.14 stock nodes · P1.15 acquire · P1.21 Logging and About · P1.22 GPU sim · P1.25 simulation Thing · P1.26 Control tab · P1.27 Gallery tab · P1.29 sample extensions]
  W3 --> W4[Wave 4: P1.23 media Things · P1.24 capture · P1.28 Settings tab]
  W4 --> A[P1.30 Checkpoint A]
```

| ID | Phase | Owns | Needs | Size | Wave | Where |
|---|---|---|---|---|---|---|
| P1.00 | Kickoff: skeletons, entry points and the assembly | Every M1 crate's entry stub, `tetera-api-core` skeleton, `tetera-server`, `owners.toml`, workspace dependencies, the app's type generation | M0 | L | 0 | L |
| P1.01 | The simulated stage | `tetera-sim-stage` | P1.00 | L | 1 | L |
| P1.02 | Simulated specimens, on the CPU | `tetera-sim-sample` | P1.00 | M | 1 | L |
| P1.03 | Compute backends: the CPU and CUDA | `tetera-compute` | P1.00 | L | 1 | L |
| P1.04 | Imaging algorithms | `tetera-imaging` | P1.00 | L | 1 | L |
| P1.05 | JPEG encoding | `tetera-jpeg` | P1.00 | S | 1 | L |
| P1.06 | The job service | `tetera-jobs` | P1.00 | M | 1 | L |
| P1.07 | The dataset store | `tetera-store` | P1.00 | L | 1 | L |
| P1.08 | The pipeline engine | `tetera-pipeline` | P1.03 | L | 2 | L |
| P1.09 | API core: conventions, errors, generated Things | `tetera-api-core` | P1.00 | L | 1 | L |
| P1.10 | The app's client | `web/src/api` | P1.00 | L | 1 | L |
| P1.11 | The app's shell | `web/src/app`, the views' placeholders | P1.00 | M | 1 | L |
| P1.12 | Server-described panels in the app | `web/src/server-ui` | P1.00 | M | 1 | L |
| P1.13 | The simulated camera, on the CPU | `tetera-sim-camera` | P1.02 | L | 2 | L |
| P1.14 | Stock nodes, on the CPU and the GPU | `tetera-nodes-stock`, `tetera-compute/src/kernels/stock/` | P1.03, P1.04, P1.05, P1.08 | L | 3 | L |
| P1.15 | The frame bus, preview and the capture buffer | `tetera-acquire` | P1.04, P1.08 | L | 3 | L |
| P1.16 | The Rust client and the test kit | `tetera-client`, `tetera-testkit` | P1.00 | M | 1 | L |
| P1.17 | Device Things | `tetera-api-devices` | P1.09 | M | 2 | L |
| P1.18 | System Things | `tetera-api-system` | P1.06, P1.09 | L | 2 | L |
| P1.19 | Gallery and dataset Things | `tetera-api-data` | P1.07, P1.09 | M | 2 | L |
| P1.20 | The View tab | `web/src/features/live-image`, its view | P1.10, P1.11 | M | 2 | L |
| P1.21 | Logging, About and the status indicator | `web/src/features/{logging,about,status}`, their views | P1.18 | M | 3 | L |
| P1.22 | The simulator on the GPU | `tetera-sim-sample/src/gpu`, `tetera-sim-camera/src/gpu`, `tetera-compute/src/kernels/sim/` | P1.03, P1.13 | L | 3 | L |
| P1.23 | Media Things: streams and frames | `tetera-api-media` | P1.15 | M | 4 | L |
| P1.24 | The capture workflow | `tetera-wf-capture` | P1.15 | M | 4 | L |
| P1.25 | The simulation Thing | `tetera-api-sim` | P1.09, P1.13 | S | 3 | L |
| P1.26 | The Control tab | `web/src/features/control`, its view | P1.12, P1.17, P1.20 | M | 3 | L |
| P1.27 | The Gallery tab | `web/src/features/gallery`, its view | P1.19 | M | 3 | L |
| P1.28 | The Settings tab | `web/src/features/settings`, its view | P1.12, P1.17, P1.18, P1.25 | M | 4 | L |
| P1.29 | Sample extensions | `extensions/samples/` | P1.08 | S | 3 | L |
| P1.30 | Checkpoint A | `configs/`, `web/e2e/`, the indexes, the demo | All of M1 | M | 5 | L |

### M2: Real devices, extensions and the service

Three independent lanes: devices, extensions and the service. P2.01 and P2.02 wait for the MIChrome 20, after P0.04, and don't hold up Checkpoint B. By the owner's word on 2026-12-27, the stage stays on grblHAL's simulator through M2, with P2.20's checks running on it in P2.07, and the Alvium takes the MIChrome 20's place, checked by P2.26 before Checkpoint B. From what P2.26 found, P2.27 makes the camera's contract say what a real camera keeps, before the freeze closes.

The kickoff measured the phases against what M1's landed at ([m2.md's sizes](phases/m2.md#sizes)). It split three of them, P2.10, P2.11 and P2.12, as each would have passed 7,500 lines. It added five, for what M2 delivers that no phase held: the lab's network and the app on it, the extension API frozen at 1.0, a node in the live view, and third-party devices from libraries, which §4.2's registries have from M2. **The critical path** is the extensions' lane: P2.08, P2.10 and P2.11; then P2.10b and P2.11b; P2.12 and P2.12b; P2.13, P2.23 and P2.19.

| ID | Phase | Owns | Needs | Size | Wave | Where |
|---|---|---|---|---|---|---|
| P2.00 | Kickoff: M2's specs, skeletons and entry points | `docs/phases/m2.md`, skeletons, stubs, `owners.toml`, the server's assembly | M1 | M | 0 | L |
| P2.01 | Tucsen I: the SDK, sessions, opening and capabilities | `tetera-tucsen` | P2.00, P0.04 | L | When the camera is attached | H |
| P2.02 | Tucsen II: streaming, unplugging, the stall watchdog | `tetera-tucsen` | P2.01 | L | After P2.01 | H |
| P2.03 | The GenICam camera core | `tetera-genicam` | P2.00 | L | 1 | L |
| P2.04 | Basler cameras through pylon, on its emulator | `tetera-pylon` | P2.03 | L | 2 | L |
| P2.05 | Allied Vision cameras through Vimba X, on its simulator | `tetera-vimba` | P2.03 | L | 2 | L |
| P2.06 | grblHAL I: serial and TCP links, the protocol, status reports | `tetera-grbl` | P2.00 | L | 1 | L |
| P2.07 | grblHAL II: moves, jogs, homing, halts, alarms, reconnecting, on grblHAL's simulator | `tetera-grbl`, `docs/hal-walkthrough/stage.md` | P2.06, and P0.06's run on the simulator | L | 2 | L |
| P2.08 | Shared memory on Windows, and the workers' job object | `tetera-shm` | P2.00 | M | 1 | L |
| P2.09 | Packages and installing them | `tetera-ext-host` | P2.00 | L | 1 | L |
| P2.10 | The Rust ABI and SDK: libraries loaded, and their nodes | `tetera-ext-abi`, `tetera-ext-sdk` | P2.00 | L | 1 | L |
| P2.10b | Frames and images across the ABI | `tetera-ext-abi`, `tetera-ext-sdk` | P2.10 | L | 2 | L |
| P2.11 | The Python package: the worker's half and the authors' API | `python/tetera_ext` | P2.00, and the owner's answer on Python | L | 1 | L |
| P2.11b | The Python worker: processes, environments and nodes | `tetera-ext-python` | P2.08, P2.11 | L | 2 | L |
| P2.12 | Workflows, panels and card types from libraries | `tetera-ext-abi`, `tetera-ext-sdk` | P2.10b | L | 3 | L |
| P2.12b | Workflows and panels from Python | `tetera-ext-python`, `python/tetera_ext` | P2.11b | M | 3 | L |
| P2.13 | The developer kit and the guide | `tetera-kit`, `docs/extensions/`, `extensions/samples/` | P2.09, P2.12, P2.12b | L | 4 | L |
| P2.14 | The extensions Thing | `tetera-api-ext` | P2.09 | M | 2 | L |
| P2.15 | The Windows service | `tetera-server/src/service`, `packaging/` | P2.00 | M | 1 | L |
| P2.16 | Power and the host's health on Windows | `tetera-api-system` | P2.00 | L | 1 | L |
| P2.17 | The app: extensions, a package uploaded, and the live view's node | `web/src/features/extensions` | P2.14, P2.22, P2.24 | L | 3 | L |
| P2.18 | The app: Power, and the host's health | `web/src/features/{power,status}` | P2.16 | L | 2 | L |
| P2.19 | Checkpoint B | `configs/`, `web/e2e/checkpoint-b/`, the indexes, the demo | Every M2 phase but those that wait | M | 6 | L |
| P2.20 | grblHAL on the real stage: a session recorded, the contract suite, the moves checked | `tetera-grbl` (fixes), `docs/hardware/grblhal.md` | P2.07, and the stage connected (Q2); replaced on 2026-12-27 by P2.07's run on the simulator | S | When the stage is connected | H |
| P2.21 | The lab's network: where the server listens, and a token | `tetera-server/src/network` | P2.00 | M | 1 | L |
| P2.22 | The app on the lab's network: the token, and the client's headers | `web/src/api`, `web/src/features/sign-in` | P2.21 | M | 2 | L |
| P2.23 | The extension API at 1.0 | `tetera-ext-api`, and every caller its changes reach | Every M2 phase but P2.19 and those that wait | M | 5 | L |
| P2.24 | A node in the live view | `tetera-api-media` | P2.00 | M | 1 | L |
| P2.25 | Devices from libraries: a camera, a stage and a light across the ABI | `tetera-ext-abi`, `tetera-ext-sdk` | P2.12 | L | 4 | L |
| P2.26 | A real camera: Allied Vision's Alvium 1800 U-507m, on Vimba X | `tetera-vimba` (fixes), `docs/hardware/allied-vision.md` | P2.05, and the camera attached | M | 6 | H |
| P2.27 | The camera's contract, as a real camera keeps it | A contract phase: the HAL's camera, `FrameMeta`, the GenICam core; `docs/adr/0038-*` | P2.26 | S | 6 | L |
| P2.28 | A way out of alarm for a stage that can't home | A contract phase: the HAL's stage, grblHAL's driver, the API's `home`, the app's alarm notice | P2.07 | S | 6 | L |

### M3: Calibration and focus

Detailed specs: [phases/m3.md](phases/m3.md).

The kickoff measured the phases against what M1's and M2's landed at ([m3.md's sizes](phases/m3.md#sizes)). It added one, P3.12, as the wizard and Settings' calibrations would together have come to about 8,300 lines, past 7,500. It moved P3.05 to wave 2, as P3.05 measures the stage by the image. M3 comes to about 42,700 lines in 13 phases, at most four at once, none estimated past 7,500. **The critical path** is the ISP's, by the work in it: P3.06, P3.07 and P3.12, then P3.11. The mapping's is as long in waves: P3.08 or P3.01, then P3.02, P3.09 and P3.11. After wave 1, M3 gained P3.13, the simulator's light, so that darks are taken on the simulator through the server: about 900 lines more, in 14 phases ([P0.01's notes](notes/P0.01.md#p313-the-simulators-light)). After Checkpoint C, it gained P3.14 and P3.15, in wave 5, for two things the checkpoint's runs found: a flat that kept a speck where two of the slide's overlapped, and two tabs of the app that lost their connection to the service. M3 comes to about 46,900 lines in 16 phases ([P0.01's notes](notes/P0.01.md#p314-and-p315-what-checkpoint-c-found)).

| ID | Phase | Owns | Needs | Size | Wave | Where | Spec |
|---|---|---|---|---|---|---|---|
| P3.00 | Kickoff: M3's specs, skeletons and entry points | `docs/phases/m3.md`, skeletons, stubs, `owners.toml`, ADR-0039, the records' keeping, the ISP's seam | M2 | M | 0 | L | |
| P3.01 | Registration and sharpness | `tetera-imaging/src/{register,focus}`, on the CPU | P3.00 | M | 1 | L | |
| P3.02 | Camera–stage mapping | `tetera-calibration/src/mapping`, `tetera-wf-calibration/src/mapping` | P3.01, P3.08 | M | 2 | L | Yes |
| P3.03 | Autofocus, and basic and smart z-stacks | `tetera-wf-autofocus` | P3.01 | L | 2 | L | Yes |
| P3.04 | Camera calibration and background detection | `tetera-wf-calibration/src/{camera,background}`, `tetera-calibration/src/{camera,background}` | P3.00 | M | 1 | L | Yes |
| P3.05 | The stage measured: range of motion, recentring, the z direction, backlash | `tetera-wf-stage`, `tetera-calibration/src/stage` | P3.01, P3.08 | M | 2 | L | Yes |
| P3.06 | Darks, flats and calibration sets | `tetera-nodes-isp/src/{dark,flat}`, `tetera-store/src/calibration`, `tetera-imaging/src/correct`, `tetera-compute/src/kernels/correct/` | P3.00 | L | 1 | L | |
| P3.07 | The ISP: white balance, colour matrix, denoising | `tetera-nodes-isp`, `tetera-imaging/src/{colour,denoise}`, `tetera-compute/src/kernels/isp/`, the sets' colour part | P3.06, P3.08 | L | 2 | L | |
| P3.08 | The simulator's calibration conditions: tilt, vignetting, dust, drift | `tetera-sim-camera`, `tetera-sim-stage`, `tetera-sim-sample`, `tetera-api-sim`, `tetera-compute/src/kernels/sim/` | P3.00 | L | 1 | L | |
| P3.09 | The calibration wizard | `web/src/features/calibration-wizard` | P3.02, P3.04, P3.05, P3.06, P3.13 | L | 3 | L | |
| P3.10 | Control: double-click to move, `a` and `c` | `web/src/features/control` | P3.02, P3.03 | M | 3 | L | |
| P3.11 | Checkpoint C | `configs/`, `web/e2e/checkpoint-c/`, the indexes, the demo | All of M3 | M | 4 | H | |
| P3.12 | Settings: the calibrations | `web/src/features/calibrations` | P3.02, P3.04, P3.05, P3.07, P3.13 | L | 3 | L | |
| P3.13 | The simulator's light | `tetera-sim-camera` (its light) | P3.06, P3.08 | S | 2 | L | |
| P3.14 | The flat at three places | `tetera-nodes-isp/src/flat` | P3.11 | S | 5 | L | |
| P3.15 | The app's streams over each Thing's socket | `web/src/api` | P3.11 | M | 5 | L | |

### M4: Slide scanning, stitching and sequences

Detailed specs: [phases/m4.md](phases/m4.md).

The kickoff measured the phases against what M1's to M3's landed at ([m4.md's sizes](phases/m4.md#sizes)). It added two. P4.11 is a contract phase (§7.5): the data and workflow APIs at 1.1, with the extension API at 1.1.0 and ABI 1 kept. It adds an artifact written and read in parts, for a deep-zoom pyramid's tiles, which ADR-0010 left for M4, and `Category::Process`, for `stitch`. It runs in wave 1, as no phase beside it uses what it adds ([P0.01's notes](notes/P0.01.md#m4s-kickoff-p400)). P4.12 takes what Checkpoint C left in finished phases' files. The kickoff also gave P4.04 the `stitch` workflow, so that P4.03 is the library alone, and moved P4.05 to wave 2, as it needs P4.03's placement, not P4.02's engine. M4 comes to about 42,800 lines in 13 phases, at most four at once, none estimated past 7,500. **The critical path** is the scan's: P4.01, P4.02 and P4.07, then P4.10. Stitching's is as long in waves but shorter in work: P4.03 and P4.11, then P4.04, P4.09 and P4.10.

| ID | Phase | Owns | Needs | Size | Wave | Where | Spec |
|---|---|---|---|---|---|---|---|
| P4.00 | Kickoff: M4's specs, skeletons and entry points | `docs/phases/m4.md`, skeletons, stubs, `owners.toml`, ADR-0015 and ADR-0007 amended | M3 | S | 0 | L | |
| P4.01 | Scan planners: snake, raster, positions, histo | `tetera-wf-scan/src/plan` | P4.00 | M | 1 | L | Yes |
| P4.02 | The scan engine, smart stacks and the scan log | `tetera-wf-scan` | P4.01 | L | 2 | L | Yes |
| P4.03 | Stitching: placement, correlation, blending | `tetera-stitch` | P4.00 | L | 1 | L | |
| P4.04 | Deep-zoom pyramids and the `stitch` workflow | `tetera-stitch/src/{dzi,stitched}`, the seeding binary's pyramid | P4.03, P4.11 | L | 2 | L | |
| P4.05 | The live stitching preview | `tetera-stitch/src/live`, `tetera-api-media/src/mosaic` | P4.03 | M | 2 | L | |
| P4.06 | Sequences: timelapse | `tetera-wf-sequence` | P4.00 | M | 1 | L | Yes |
| P4.07 | The Slide Scan tab | `web/src/features/slide-scan` | P4.02, P4.05 | L | 3 | L | |
| P4.08 | The Sequence tab | `web/src/features/sequence` | P4.06 | M | 2 | L | |
| P4.09 | The deep-zoom viewer | `web/src/features/{viewer,gallery}` | P4.04 | L | 3 | L | |
| P4.10 | Checkpoint D | `configs/`, `web/e2e/checkpoint-d/`, the indexes, the demo | All of M4 | M | 4 | H | |
| P4.11 | The data and workflow APIs at 1.1: artifacts in parts, and a category for processing | A contract phase: `tetera-data-api`, `tetera-workflow-api`, `tetera-ext-api`; `docs/adr/0047-*` | P4.00 | L | 1 | L | |
| P4.12 | What Checkpoint C left | The files of Checkpoint C's findings, each a finished phase's | P4.00 | S | 1 | L | |

### M5: Analysis and the Workspace

Each analysis feature is an extension in `extensions/`, using only `tetera-ext-api`.

| ID | Phase | Owns | Needs | Size | Wave | Where |
|---|---|---|---|---|---|---|
| P5.00 | Kickoff | `docs/phases/m5.md`, skeletons | M4 | S | 0 | L |
| P5.01 | Colour spaces: XYZ to CIELAB, and colour differences | `extensions/colour` | P5.00 | M | 1 | L |
| P5.02 | Deconvolution: PSFs and Richardson–Lucy on the GPU | `extensions/deconvolve` | P5.00 | L | 1 | L |
| P5.03 | Depth from focus | `extensions/depth` | P5.00 | L | 1 | L |
| P5.04 | Tiled z-stacks, raster and position scans | `extensions/scans` | P5.00 | M | 1 | L |
| P5.05 | 3D volumes, served and shown with VTK.js | `extensions/volume`, `web/src/features/volume` | P5.00 | L | 1 | L |
| P5.06 | Object recognition: nuclei, in Python | `extensions/py-nuclei` | P5.00 | M | 1 | L |
| P5.07 | The Workspace: recipes and runs | `tetera-api-pipeline`, `web/src/features/workspace/recipes` | P5.00 | L | 1 | L |
| P5.08 | The Workspace: measurements and annotations | `tetera-api-data/src/annotations`, `web/src/features/workspace/measure` | P5.00 | L | 1 | L |
| P5.09 | The Workspace: reports | `tetera-report`, `web/src/features/workspace/reports` | P5.07, P5.08 | L | 2 | L |
| P5.10 | Checkpoint E | the indexes, the demo | All of M5 | S | 3 | H |

### M6: Release 1.0

| ID | Phase | Owns | Needs | Size | Wave | Where |
|---|---|---|---|---|---|---|
| P6.00 | Kickoff | `docs/phases/m6.md` | M5 | S | 0 | L |
| P6.01 | The installer, and third-party notices | `packaging/` | P6.00 | M | 1 | L |
| P6.02 | Performance on the instrument | Whichever crates the measurements point to, assigned at kickoff | P6.00 | M | 1 | H |
| P6.03 | The user's guide | `docs/user-guide/` | P6.00 | M | 1 | L |
| P6.04 | A 24-hour soak | `xtask/src/soak`, the notes | P6.01, P6.02 | S | 2 | H |
| P6.05 | Release 1.0 | The release notes, the version | All of M6 | S | 3 | H |

## 9. The OpenFlexure feature map

The OpenFlexure Microscope's basic features, as microscope's plan listed them (`microscope:docs/milestone-1/implementation-plan.md`, §6), and the phases that bring each one.

| Area | Feature | Phases |
|---|---|---|
| Shell | Vertical tab rail; light, dark and system themes; Shift+↑/↓ between tabs; `?` for the shortcuts | P0.03, P1.11 |
| View | Full-window live stream; turning the stream off; a flash on capture | P1.15, P1.20, P1.23 |
| Control | Position fields, Move, Set home, Move home with a confirmation | P1.17, P1.26 |
| Control | D-pad and focus jogs, keyboard jogging, scrolling to focus | P1.26 |
| Control | Double-click to move; `a` to autofocus; `c` to capture | P3.02, P3.03, P3.10 |
| Slide Scan | A choice of workflow with its own settings; histo, snake and raster scans; background detection; smart z-stacks | P3.03, P3.04, P4.01, P4.02, P4.07 |
| Slide Scan | Live stitching preview, scan log, cancelling, image count and duration, ZIP download, stitching automatically | P4.02, P4.04, P4.05, P4.07 |
| Sequence | Timelapse: duration, interval, autofocus before each capture | P4.06, P4.08 |
| Gallery | Detailed and thumbnail cards, pages, a type filter, bulk actions, Delete all, downloads | P1.19, P1.27 |
| Gallery | Deep-zoom viewer with brightness, contrast and saturation, full screen, a slider through a sequence | P4.04, P4.09, P4.11 |
| Settings | Display; stage-control preferences; the camera's manual settings with a small stream | P1.28 |
| Settings | Camera calibration; the stage's z inversion, recentring and range-of-motion test; camera–stage mapping | P3.02, P3.04, P3.05, P3.12 |
| Calibration | A first-run wizard, which Settings can start again | P3.09 |
| Logging | The log, grouped, filtered by level, in pages, downloadable | P1.18, P1.21 |
| About | Host, version, hardware, intended use | P1.18, P1.21 |
| Power | Shut down, restart | P2.16, P2.18 |
| Simulation | A simulated camera with specimens, noise and density; a simulated stage with backlash and limits | P1.01, P1.02, P1.13, P1.25 |

Beyond OpenFlexure, from goal.md: the Workspace (M5), the status indicator (P1.21), GPU processing with CPU twins (P1.03, P1.14), Rust and Python extensions (M2), and the extension nodes and workflows (M5).

## 10. Risks

| ID | Risk | What is done about it |
|---|---|---|
| R1 | Tucsen's Windows SDK behaves differently from the Linux kit: its names, its defaults (Windows turns the flips on), its profile folder | P0.04 reads it before any driver work. The driver sets every setting at open, as Tetera's did |
| R2 | The MIChrome 20 stalls until it is power-cycled, as it did three times in WSL | P2.02's watchdog notices, the status says so, and the driver reconnects. If the camera stays stuck, the app tells the user to replug it |
| R3 | The slower link Tetera saw from 2026-12-17 persists on Windows | P0.04 tries the laptop's other USB 3 sockets, and other cables |
| R4 | Windows' power settings hold the GPU's clock low, more so on a laptop (battery, heat) | The doctor reports the clock under load and whether the laptop is on mains; P0.04 sets the power plan |
| R5 | The stage isn't connected yet (Q2) | The driver is built and tested on grblHAL's simulator and a fake (P2.06, P2.07). By the owner's word on 2026-12-27 the simulator stands in for the stage through M2, P2.20's checks running on it in P2.07; a check on the stage waits until one is connected. M3's and M4's stage work runs on our simulator until then, and their checkpoints are run again on the stage |
| R6 | A frozen interface proves wrong once implementations depend on it | The HAL is checked against all four devices' SDKs or stand-ins before it freezes (P0.08, P0.08b, P0.14). Changes go through §7.5 |
| R7 | Parallel phases collide | Ownership checked by `gate pr` (§7.2); shared files settled at kickoffs (§7.3) |
| R8 | The laptop's 16 GB under four parallel builds, and the camera's buffers beside them | Four agents at most, four jobs each or two under 4 GB free, separate targets on D:, the doctor's memory check; hardware measurements run with no build beside them (§7.4) |
| R9 | GPL code from OpenFlexure creeps in | Spec-first phases; no OpenFlexure source open while writing; OpenFlexure screenshots outside git |
| R10 | The Basler and Allied Vision drivers are proven only on simulated cameras, which lack a real camera's timing, link limits and faults. Vimba X's release notes report wrong colours from its simulator's moving test image in Bayer formats | P0.05 lists what the simulated cameras can't show, and P2.04 and P2.05 test those paths against fakes instead. A real camera's check is a phase of its own once the owner has one (Q11): P2.26, on an Alvium 1800 U-507m, from 2026-12-27 |
| R11 | Ported code carries its source's assumptions: WSL's paths and clock, microscope's 8-bit `CameraApi` | Each file is reviewed as it is ported; `xtask` catches direct clock calls and hard-coded `/` |
| R12 | teta-wot lacks something Tetera3 needs | Fix it upstream in `../teta-wot` first, as Tetera's ADR-0004 did |
| R13 | The laptop is now the instrument: 8 GB of GPU memory where Tetera had 12, and one machine for building, testing and measuring | GPU memory budgets are set for 8 GB, and M4's stitching and M5's deconvolution work in tiles that fit. The performance suite records the laptop's figures as the budgets |
| R14 | grblHAL's simulator calls itself a proof of concept, under heavy development | P0.06 pins the build it uses. Where it disagrees with grblHAL's documentation, the fake follows the documentation and the notes record the difference |

## 11. Open questions

The owner decided Q1, Q2, Q8, Q11, Q12 and Q15 on 2026-12-21. Each of the others has the answer this plan assumes until the owner says otherwise.

| ID | Question | Answer |
|---|---|---|
| Q1 | Where do the hardware phases and checkpoints run? | **Decided:** on this laptop. The owner moves the MIChrome 20, and later the stage, to it (§3). The MIChrome 20 isn't attached yet, so its phases wait for it (§7.1); an Alvium 1800 U-507m takes its place in M2 (P2.26) |
| Q2 | Is the grblHAL stage connected now? | **Decided:** not yet; it comes later. Until then grblHAL's simulator stands in (R5). On 2026-12-27 the owner chose the simulator in the stage's place for M2: the orchestrator built it, and P2.20's checks run on it, in P2.07 |
| Q3 | JPEG: libjpeg-turbo, as Tetera used, needs CMake (inside Visual Studio) and NASM; nvJPEG ships with CUDA but needs its own FFI | libjpeg-turbo, with NASM 3.02 and Visual Studio's CMake, both on the laptop since 2026-12-21. Its IJG licence is allowed for `turbojpeg-sys` alone, as in Tetera (the owner's word, 2026-12-21), and acknowledged in `THIRD_PARTY_NOTICES.md`. nvJPEG is measured later if the preview falls short |
| Q4 | Is the app served on loopback only, or on the lab's network? | Loopback in M1. The lab's network, with teta-wot's bearer authentication, from M2 |
| Q5 | Which account does the service run as? | LocalSystem, as teta-wot's installer makes it. A narrower account later |
| Q6 | The dataset format | OME-Zarr v3, as Tetera, through `zarrs` |
| Q7 | Dependency rules | As Tetera: licences from `deny.toml`'s list; versions at least two weeks old; a new kind of dependency goes to the owner first. Advisories whose fix is too new are brought to the owner when found |
| Q8 | Approvals | **Decided:** a standing approval for M0's rest, M1 and M2, the Tucsen camera's phases aside (2026-12-21), for M3 on the same terms, through its close (2026-12-28), and for M4 on M3's, through its close (2026-12-31). The orchestrator pushes each phase's branch, opens its pull request, and merges it by rebase after rerunning `gate pr`, one at a time; it starts up to four phase sessions at once, and archives each once its pull request has merged. It runs each checkpoint's demo script and goes on (§6.1). It decides within the rules: a phase allowed whole up to 7,500 lines, and crates and npm packages at least two weeks old under `deny.toml`'s licences. A new kind of dependency, a licence outside the list, or an ignored advisory still goes to the owner, gathered at a kickoff where it can be. It installs tools and sets the user's own settings; the administrator's steps, such as Windows' long paths, installing the service and the firewall's rules, are the owner's, and a real camera or stage moves only with the owner's word in the session |
| Q9 | The app's languages | English only, with its strings kept in one place so translations can come later |
| Q10 | The lights | Set by hand until chosen; the `illumination` Thing drives the simulator's light from M1 |
| Q11 | Which Basler and Allied Vision cameras? | **Decided:** their SDKs' simulated cameras, pylon's camera emulator and Vimba X's camera simulator. A real camera's check becomes a phase of its own once the owner has one (R10). On 2026-12-27 the owner attached an Alvium 1800 U-507m, serial number 01494, in the MIChrome 20's place: P2.26 checks the Vimba X driver on it |
| Q12 | The rail: goal.md's tabs (Control and Live View, Scan workflow, …) or OpenFlexure's (View, Control, Slide Scan, Sequence, Gallery)? | **Decided:** OpenFlexure's, plus Workspace: View, Control, Slide Scan, Sequence, Gallery and Workspace; Settings, Logging, About and Power; the status indicator at the rail's foot. Control holds the camera and stage controls beside the live view. goal.md now says the same |
| Q13 | Themes and accent: goal.md asks for OScope's; OpenFlexure's accent is magenta | OScope's tokens, with an accent the user may choose, magenta among them (as microscope's ADR-0047) |
| Q14 | How many phase sessions at once? | Four on the laptop, with hardware measurements run alone (§7.4) |
| Q15 | Port 5000 and OpenFlexure's Thing names | **Decided:** port 5000, with OpenFlexure's Thing names, as microscope did: familiar to OpenFlexure users, with no promise of compatibility |
