# Lessons from microscope, OScope, Teta and Tetera

What four earlier attempts at this software taught, read from their repositories on 2026-12-21, for Tetera3 to start from. Paths like `Tetera:docs/m1/retrospective.md` point into `D:\repos\Tetera`, and `microscope:` into `D:\repos\microscope`.

## The four attempts

| | microscope | OScope | Teta | Tetera |
|---|---|---|---|---|
| Started | 2026-10-08 | 2026-11-10 | 2026-11-26 | 2026-11-26 |
| Platform | Windows | Windows and Linux, Tauri | WSL2 | WSL2 only (ADR-0003) |
| How it was built | 57 small phases in 8 days, then a hardware milestone | Planned, then phase by phase | One pass | 221 pull requests in 25 days, a phase each |
| Size | About 29k lines of Rust, 31k of app code; 35 ADRs | Plan and M1's start, 140 commits | About 2,300 lines of Rust and a small app | About 192k lines of Rust, 91k of app code, 48k of docs; 48 ADRs |
| How far it got | The OpenFlexure Microscope's features on a simulator; then pylon and Vimba X loading, Basler cameras (on pylon's emulator) and Zaber stages, awaiting the hardware | M1 begun | Every feature thinly, on the simulator | M1–M4 on the simulator; M5's camera half on the real MIChrome 20; the stage never connected |

microscope matched the [OpenFlexure Microscope](https://openflexure.org/)'s features and interface. Teta and Tetera share a build spec (`Tetera:docs/goal.md`), which Tetera3's [goal.md](goal.md) revises. Teta shows one extreme, everything at once and shallow. Tetera shows the other, everything deep, with the hardware last.

## Tetera3's three principles

The owner's, from the review of 2026-12-21. Everything below serves them.

### 1. Extensibility is a first-class feature

Tetera added extensions in its second milestone, to a host that wasn't built for them, and the host had to grow for each one (`Tetera:docs/m3/retrospective.md`). In Tetera3, the extension points exist from the first milestone, and **Tetera's own features use them too**:

- devices (cameras, stages, lights) are registered through a device-provider registry, which first-party drivers and third-party extensions both use;
- processing nodes, workflows, UI panels and Gallery card types are registered the same way;
- the extension API is a crate of its own, versioned, with a guide and samples, and the host's code may not reach around it;
- out-of-process extensions (Rust DLLs through a C ABI, and Python workers) use the same registries.

### 2. The HAL and the simulated camera and stage first, then the hardware

The HAL's traits, their contract suites, and a simulated camera and stage that pass those suites come first. Real drivers follow, one per device, each passing the same suites: the MIChrome 20 (Tucsen), Basler cameras (pylon), Allied Vision cameras (Vimba X), and the grblHAL stage.

What Tetera taught still applies to how the HAL is designed:

- **Check the HAL against every real SDK before freezing it.** Tetera's simulator was built to an imagined camera, and the real one differed: no binning except the sensor's modes, modes that can crop, padded rows, and a readout that depends on a link rate the SDK measures. microscope walked its interfaces through three real targets before any code depended on them (`microscope:docs/adr/0018-hardware-abstraction-through-teta-wot-interfaces.md`), and few were revisited.
- **Start the real drivers as soon as the HAL is frozen,** in parallel with the rest, not after four milestones.
- **Record SDK sessions and replay them in tests,** as Tetera's Tucsen driver did, so drivers can be tested without the device.

### 3. The OpenFlexure Microscope's basic features and experience

Tetera3 keeps the OpenFlexure Microscope's basic features and user experience, as microscope did (`microscope:docs/milestone-1/implementation-plan.md`, §6):

- a vertical rail of tabs, a prominent live image, compact controls, light and dark themes;
- stage control with a D-pad, keyboard jogging, scrolling to focus, and double-clicking the image to move there (through the camera–stage mapping);
- autofocus, capture and help on single keys (`a`, `c`, `?`);
- slide scanning with a choice of workflow, background detection, smart z-stacks, a live stitching preview and a scan log;
- timelapse sequences;
- a Gallery of cards, with a deep-zoom viewer;
- a first-run calibration wizard, which Settings can start again;
- Logging, About and Power.

**The OpenFlexure Microscope's server and web app are GPL-3.0, and Tetera3 is MIT.** OpenFlexure is a reference for behaviour, never a source: its features, workflows, interaction patterns and Thing names may be mirrored, but none of its code, styles, icons, images or prose may be copied or translated. Phases that implement its behaviour start from a spec in our own words (`microscope:docs/adr/0002-independent-implementation-of-openflexure-inspired-behaviour.md`). microscope's own code is the owner's, under MIT, and may be ported.

## What to keep

These are the practices the retrospectives credit with catching real faults.

- **The simulator with a ground truth over HTTP** (`Tetera:docs/m3/retrospective.md`). Each example checked what it produced against what the simulator knew: a stitched tile within a pixel of its true place, a depth within half a step. A mistake showed up as a number, not as a picture that looked wrong.
- **A simulator with real faults:** microscope's backlash, tilted focal plane, travel limits and optical effects gave autofocus, mapping and scanning something real to work against, and switching them at runtime made each one testable.
- **A CPU twin for each GPU kernel,** with a test that compares them bit for bit or within a bound.
- **Each test with its own server,** its own data root and scratch folder, on a port the system picks. Tests wait for a condition, never for a fixed time.
- **The app's client generated from the server's OpenAPI document,** and checked at each gate. A route that changed broke the app's types instead of a page in the owner's hands.
- **Server-described UI** (`microscope:docs/adr/0024-server-described-ui-elements.md`): a driver or a workflow describes its own settings panel, and the app draws it with generic renderers, so new hardware needs no change to the app.
- **One camera Thing for every GenICam SDK** (`microscope:docs/adr/0044-one-camera-thing-for-every-sdk.md`): pylon and Vimba X both name their features by GenICam, so one driver core serves both, over a small trait per SDK.
- **Breaking detectors on purpose,** and running mutants on whatever detects, supervises or recovers. This found faults in the detectors themselves.
- **Extensions use only the public extension API.** The Python worker runs as its own supervised process, so it can crash or hang while the service carries on; Tetera's soak killed it 29 times an hour.
- **Local gates in tiers** (quick before a commit, phase before a pull request, full at a checkpoint) instead of GitHub CI.
- **The app's checkpoints as end-to-end workflows,** by pointer and by keyboard alone, with axe on every route and dialog in both themes, and tests on the design tokens' contrast.
- **`teta-wot` as the HTTP layer.** It runs on Windows, can run as a Windows service, and is compatible with LabThings, which the OpenFlexure Microscope's server is built on.
- **A driver behind a trait, with sessions recorded and replayed** (Tucsen, P5.03a), and an SDK's own emulator where it has one (pylon's camera emulator).

## What to change

### 1. Windows only

Tetera chose WSL2 at the start (ADR-0003), and paid for it in every milestone:

- **The clock (R11).** WSL2's wall clock steps about 1.65–2 s every 32 s, and its monotonic clock ran from 7% slow to 9% fast. That caused flaky tests, mutants tested on stale binaries, rates measured 6% short, and a status that read *Degraded* mid-test.
- **The camera through USB/IP.** It needed usbipd-win, a logon task, a udev rule and the SDK's config file, and while WSL holds the camera, Windows can't use it. USB/IP itself carried the full rate on 2026-12-15 and 16 (`Tetera:docs/hardware.md`, the verdict). Since 2026-12-17, though, the SDK has measured a slower link at each open and slowed its readout to match: about 130–140 MB/s against the 289 MB/s mode 0 needs, so mode 0 runs at about 7 fps instead of 14.5. The cause was never found. The SDK times that link itself, probably on WSL's clock, and the USB socket and replugging also moved it.
- **No start without a login** (R7), and power actions only through interop and a Windows task.
- **Disks filling up:** the build directories and the gates' fresh clones (about 100 GB for each G2) filled C: three times.

By M5 the owner had chosen Windows as a second platform (ADR-0048, on branch `win/specs`). Tetera3 runs on Windows alone, and a first-week spike on the instrument measures the camera on Tucsen's Windows SDK.

### 2. Build the app alongside the backend

Tetera's M1–M3 built the backend for a front end that didn't exist yet. When M4 built the app, the server's half of each page had to be added as the page was written (uploads, drawing on the viewer, the 3D volume, the simulator settings), and those phases ran past 2,000 lines. In Tetera3, each feature's server half and app half are planned together.

### 3. A lighter process, built for parallel work

Tetera's per-phase process included an estimate committed before the code, notes from a template, a manual test, mutants, ADRs, examples with a `--smoke` mode, and a tiered gate. It caught real faults, but:

- the phases multiplied (M4's 12 planned phases became 75; M3's 10 became 30), and the plan grew to 385 KB;
- the owner's checkpoints and demos piled up unrun (D, E, F, G and H, and M2's and M3's demos);
- the line-count estimates ran ×1.30 to ×1.42 short every milestone, and microscope's ran short too (27 of 48 phases over budget), so the ritual cost more than it predicted;
- tests consistently came out larger than the code (×1.37 to ×1.56 of their estimates);
- **one phase at a time:** every phase waited for the previous one to merge, and the single `tetera-api` crate (29k lines) was a crate every feature touched.

For Tetera3:

- **Crates own their phases.** A phase changes one crate, or one app feature folder, so phases that don't depend on each other can run at once, in separate worktrees, without touching the same files.
- **Interfaces first.** The traits and types that parallel phases build against are written and frozen in phases of their own.
- **Demos at milestone checkpoints,** which the owner actually runs before the next milestone starts.
- **ADRs only for decisions that are hard to undo,** and size classes instead of line estimates.

### 4. Breadth after depth

Tetera built reports and templates, annotations, a VTK.js 3D volume, depth maps as surfaces, deep zoom and nuclei detection before the stage had moved once. The goal's feature list is the destination, not the first milestone.

### 5. Make time injectable, and keep latency out of unit tests

Most of the tests that failed by chance, in Tetera and microscope both, involved time: latency asserts, clock tests, animations, a free port taken under load. Tetera3 routes every clock read through an injectable clock from the first commit, keeps timing budgets in a performance suite of their own, and never asserts a wall-clock duration in a unit or integration test.

### 6. Watch performance continuously, on the instrument's own PC

Several regressions were found only at a milestone's close: the live view slowing after a capture, the simulated camera's 13.8 s frame across a long move, and a GPU held at 780 of its 2,100 MHz by Windows' power settings. A small benchmark set runs in the phase gate and is compared with the previous run on the same machine.

### 7. Look at the pages, not only the numbers

Checkpoint D's mosaics were darker than the slide and had black margins. Every example had checked its numbers and passed. Screenshots compared with baselines belong in the gate from the first page, as microscope had them.

### 8. Test on the defaults, and keep each test's environment its own

microscope's dense test samples hid a failure on the default, sparse sample, and its tests read the developer's settings folder, a shared build directory, or a port someone else was using (`microscope:docs/milestone-1/retrospective.md`).

### 9. Smaller things

- **A shared HTTP client for examples and tools** from the start. Examples that each wrote their own client cost about a third more lines.
- **The simulator's cost and fidelity,** decided up front: only as real as the workflows and tests need.
- **Dependency age rule** (two weeks): keep it, but expect advisories with fixes still too new, and decide in advance how they're handled instead of ignoring them with an expiry date.
- **Memory in soaks:** account for the allocator's caching (glibc kept about 250 MiB of freed stitch buffers in Tetera's soak), and on Windows measure the private page count (`PrivateMemorySize64` misled microscope's soak).
- **Porting:** Tetera couldn't read OScope's source. Tetera3 can port Tetera's and microscope's code, both MIT and the owner's; OpenFlexure's, never.

## Decided for Tetera3

The owner's choices on 2026-12-21, with the review of the same day folded in:

1. **Windows 11 only,** natively (`x86_64-pc-windows-msvc`), as a Windows service that starts at boot, with CUDA on the NVIDIA GPU. No WSL2, and no Linux build.
2. **Port the proven pieces** of Tetera and microscope into a fresh architecture, as each phase needs them, each named in the notes with its source.
3. **Extensibility first:** the extension API and its registries from the first milestone, used by Tetera's own drivers, nodes, workflows and panels.
4. **The HAL and the simulated camera and stage first,** then the real devices: the MIChrome 20, Basler and Allied Vision cameras (on their SDKs' simulated cameras until real ones are at hand), and the grblHAL stage (on grblHAL's own simulator until it is connected). The HAL is checked against every one of their SDKs before it is frozen.
5. **The OpenFlexure Microscope's basic features and experience,** implemented independently of its GPL code.
6. **A process built for parallel work:** phases tied to crates, interfaces frozen first, so several agents can work at once; demos at milestone checkpoints; ADRs only for hard-to-undo decisions; size classes, not line estimates; fast local gates.
7. **One machine:** this laptop is both the development machine and the instrument. The owner moves the MIChrome 20, and later the stage, to it.

## What carries over unchanged

The instrument: the Tucsen MIChrome 20 (5472 × 3648, 2.4 µm, 14.5 fps, colour), a grblHAL XYZ stage over serial, objectives, and a Windows PC with an NVIDIA GPU: an RTX A2000 12 GB in Tetera's instrument PC, and now this laptop's RTX 3070 Ti Laptop GPU, 8 GB. The goal's feature list ([goal.md](goal.md)). `Tetera:docs/hardware.md` and Tetera's M5 notes hold what was measured on the camera and its SDK, and `microscope:docs/milestone-2/notes/P03b-sdks.md` how pylon and Vimba X load on Windows.
