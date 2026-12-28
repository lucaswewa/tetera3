# ADR-0016: The simulator

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.01, with what P1.02 and P1.13 decided, each named; P1.22 amends it for the GPU
- **Amended:** 2026-12-23, by P1.22. The simulator draws on the GPU once the server installs it there, each kernel held to its CPU twin (decisions 27 to 30, On the GPU)

## Context

Until the devices come, the simulated instrument is the instrument (plan §4.3, ADR-0002): every test, the dev server and the app run on it. It stays after them, as the instrument the tests and the dev server use.

M1's first wave writes it in three crates, side by side:
- **`tetera-sim-stage`,** the stage (P1.01);
- **`tetera-sim-sample`,** the specimens on the slide (P1.02);
- **`tetera-sim-camera`,** the camera that draws the slide under the stage (P1.13).

Later phases build on them. P1.22 renders on the GPU, P1.25 serves the simulation's controls as a Thing, and P3.08 adds tilt, vignetting, dust and drift.

Each crate ports Tetera's simulator (`crates/tetera-sim` at `407aeb6`) and, for the stage, microscope's (`crates/microscope-sim`). Both ran on a simulated clock of their own. Tetera's also reported the stage's position at a rate, as a serial link does.

The layers (ADR-0004) let the camera depend on the specimens and on `tetera-compute`, and the stage on nothing of the simulator's. The three meet through the HAL. The camera finds the stage in its `Setup`'s devices, which are made first (ADR-0015), and reads it as any stage is read. The simulation's own controls reach each device through `as_any` (ADR-0008, rule 9).

## Decision

### The whole simulator

1. **Each simulator is a HAL device behind a provider,** made in the assembly like any device (ADR-0015). It passes its kind's contract suite on its defaults. The HAL sees nothing of it that a real device doesn't show.
2. **Its time is its clock's** (ADR-0005; ADR-0008, rule 6). What it does is worked out from the time alone, so the same commands at the same times give the same results, bit for bit. On a `ManualClock`, a test sees each step exactly.
3. **Its controls, faults and ground truth are on its own type,** which `as_any` gives (ADR-0008, rule 9): the stage's `inject` and `truth`, and the camera's `inject` and `truth()`. A position, a state or an event is the HAL's, never the simulator's alone.
4. **Positions are in µm,** x to the right and y down, as the camera sees the slide (ADR-0005).

### The stage (P1.01)

5. **Moves are trapezoids.** Each move is a straight line, from rest to rest. Along it, the stage speeds up at a constant acceleration, cruises, and slows down at the same rate. A move too short to reach its speed is a triangle.
   - Each axis keeps to its own fastest speed and acceleration. The most limited axis sets the pace along the line, as grblHAL's planner does.
   - A move's duration is rounded up to the nanosecond, and it ends exactly on its target then. This is Tetera's profile.
6. **Its states are grblHAL's:** Idle, Run, Hold, Jog, Home and Alarm. The HAL reads them as its five, a hold as moving, as the grblHAL driver will (`docs/hal-walkthrough/stage.md`).
   - Its alarms keep grblHAL's numbers: 1 for a hard limit, 2 for a soft limit, 6 for a homing reset, 11 for homing needed, and 17 for a motor fault.
   - Only homing ends an alarm.
7. **A halt is grblHAL's feed hold, then its reset.** A move or a jog slows to rest at its acceleration; a jog's cancel does the same. A homing can't be held, so the reset stops it dead, in alarm 6.
8. **Homing is Tetera's:** z to its home first, then x and y together, at the homing speed, each axis kept to its fastest; then a pause to locate the switches. Once homed, the carriage is where the motors are.
9. **Soft limits: the HAL's check first, the controller's behind it.**
   - The HAL refuses a target beyond the travel before anything moves (ADR-0024), so a target never reaches the controller's soft limits.
   - The stage keeps grblHAL's check behind the HAL's: the feed holds, the stage alarms (2), and its position is kept. A fault on demand, `SoftLimit`, sends the next move into it, as a controller whose own travel is shorter than the HAL's would.
10. **It has a scale, in steps per µm, for each axis,** as grblHAL's `$100`–`$102` are per mm.
    - Its motors stop on whole steps: each target is taken to its nearest step within the travel.
    - It reports its position on whole steps.
    - Its resolution is its coarsest step.
11. **Backlash is two things:**
    - **Compensation** is the HAL's (ADR-0024): each axis reaches its targets from one side.
    - **Play** is a property of the stage's drive, its dead band, as microscope's model has it. The carriage follows each motor within half its play either way. A motor that keeps on one way pushes the carriage along; one that turns back turns through the play before the carriage moves.
12. **Its truth sits beside its report.** The reading is where the motors are, on whole steps, as a stepper stage without encoders reports itself. The truth is where the carriage, and the slide on it, is.
    - `truth()` gives both now, with the controller's state and its alarm.
    - `truth_at(t)` gives them at another moment, as far back as the last command and ahead as far as nothing changes.
    - M3 measures backlash against the truth.
13. **Its faults come on demand,** through `inject`:
    - a **stall:** its motors stop dead halfway through the next move's time, in alarm 17, with an error event;
    - a **refused move:** the next move, jog or homing is a hardware error, and nothing moves;
    - a **soft limit** (9);
    - a **hard limit,** now: it stops dead in alarm 1, with an error event;
    - a **disconnection,** and back again, in alarm 11.

    Each is seen by the HAL's suite.
14. **Its readings are exact,** from the clock, when they are read. A thread for each motion ends it on time, so its events come without anyone reading.
15. **Its defaults are Tetera's virtual stage, its travel about the origin.**
    - x and y: 100 × 75 mm at 20 mm/s and 200 mm/s².
    - z: 10 mm at 2 mm/s and 20 mm/s².
    - 3.2 steps a µm, so 0.3125 µm a step, and no play.
    - Homing at 5 mm/s to the origin, and a quarter of a second to locate the switches there.
    - It starts at the origin, idle. That is near the camera's focus on its defaults (21), so the instrument starts near focus, and z can go either side of it.
16. **The provider `sim-stage`** has flat settings, version 1, each a top-level property as the panel's bindings are. Its panel has a section for each axis, then one for homing and one for where it starts.

### The specimens (P1.02)

17. **A specimen gives transmittance:** linear, 1 for glass, at any depth in layers of 0.5 µm, through views and patches.
18. **Tiles are 256 pixels.** Their levels are 0.04 µm × 2^ℓ a pixel, to level 8, each box-filtered from the one below.
19. **Pixels are drawn by their index on a level,** so tiles are seamless to the bit.
20. **The ground truth is beside each specimen.** Its configuration is tagged by its kind. The GPU's hook is `Renderer`, through `gpu::renderer()` and `Options`.

### The camera (P1.13)

21. **Where it looks:** the sensor's middle looks at the stage's x and y, in the slide's plane as the camera sees it, x to the right and y down. A pixel is the site's pitch over the magnification, times its binning.
    - **Its focus** is a flat focal plane at the stage's z less the settings' `focus_z_um`. The slide's surface is the specimen's.
22. **What it draws:** the specimen in depth groups as thick as the depth of field, one centred on the focus, each blurred for its distance from focus. A tilted slide is drawn at levels, each pixel weighing them by its height.
    - **The blur blurs the light,** not the stains, so focusing keeps the light. It is exact while small and three boxes when large, with a σ of 48 pixels at most.
23. **The sensor** follows Tetera's model: the RGGB mosaic, the shot and read noise, the dark current, the fixed pattern, the crosstalk, the well and the bits. A frame repeats exactly from its seed and its number.
24. **Its timing:** a rolling shutter, each row the mode's fastest frame over its rows. Free-running frames come each frame time, as the HAL's `frame_time` gives it.
25. **Its losses, faults and truth:**
    - `NoBuffer` with no buffer, and `Missed` for frames that fell behind or were dropped on demand. Each is said and counted.
    - Its faults are a stall, a disconnection, and frames dropped on demand.
    - Its truth is `FieldTruth`, beside each frame.
    - The renderer's hook is `gpu::renderer()`, asked as the camera is made, as P1.02's is.

### Where the camera looks on the stage

26. **The camera images where the stage reports it is,** through `Stage::reading` at each frame's start and end (P1.13), not its truth. The layers let the camera reach the stage only through the HAL, and the HAL has no truth. So in M1 the stage's play doesn't show in the images.
    - For M3 to see it, the camera will image the stage's truth when the stage is the simulated one. That takes an edge from `tetera-sim-camera` to `tetera-sim-stage` in the layers, and `truth_at` at the exposure's times.
    - P3.08, which owns both crates, decides it.

### On the GPU (P1.22)

27. **The GPU is installed, not found.** `tetera_sim_camera::gpu::install` takes the server's CUDA device, once its compute has one. It makes the simulator's kernels once, with a VRAM budget of its own, 1 GiB, and installs both crates' renderers. Until then, and in every test, the CPU draws.
    - A specimen or a camera asks for its renderer as it is made, so one made before the install draws on the CPU for its life.
    - A frame or a tile the budget hasn't the room for, or one larger than a specimen draws at once, is left to the CPU.
28. **What the GPU draws:** an H&E section's tiles, and each frame's path as the stage moves, its blurs, densities and light, and its sensor's noise and mosaic.
    - Blobs, pictures and glass are drawn on the CPU, where they are quick.
    - The host plans each frame as the CPU does: its levels, depth groups, blurs and margin. It also resamples each view from its tiles.
29. **Each kernel follows its CPU twin's order of operations,** compiled without fused multiply-adds, so only CUDA's transcendental functions differ, in their last bits. The bounds the twins are held to:
    - **A tile's transmittance:** within 2 × 10⁻⁶ of the CPU's, plus 10⁻⁵ of itself.
    - **The blurs:** bit for bit.
    - **A field:** within 10⁻⁴ photoelectrons a ms, plus 2 × 10⁻⁶ of itself.
    - **A raw frame:** each count within one of the CPU's. At most 0.01 % of counts differ, or 0.2 % where the GPU draws the tissue's tiles too.
30. **Each kernel has a fault behind `TETERA_BROKEN`,** built by `Sim::broken`, and its twin test catches it.

## Consequences

- **A test on a `ManualClock` sees every move take exactly its time,** and every fault come when it is asked for.
- **The suite runs on the stage in real time,** on its defaults, from an alarm, and with play and coarse steps, in about three seconds each.
- **On the simulated stage, the controller's soft-limit alarm comes only on demand.** A real stage meets it when its controller's travel disagrees with the driver's settings. The simulated one shows how the HAL sees it, so the stage Thing and the app can be tested against it.
- **Its readings come at once, exact.** A grblHAL driver's readings are a status report's, up to 200 ms old at 5 Hz. The driver's own tests cover that, not the simulator's.
- **The simulated instrument starts near focus,** with z free either side, and homing takes it back there.
- **With no play by default,** the truth and the report differ only within a step. M3's backlash work sets play in the stage's settings.
- **A frame drawn on the GPU is its CPU twin's within a count, not to the bit.** A test that compares frames from the two holds them to that bound. A test that compares a frame with an earlier one compares within one renderer: each repeats exactly from its seed and its number.

## Alternatives considered

- **Soft limits that alarm where the HAL refuses.** The spec's "soft limits that raise an alarm", taken literally, would put a target beyond the travel into alarm. ADR-0024 and the HAL's suite refuse such a target as an invalid argument, with nothing moved and nothing said, so the alarm stays behind the HAL's check (9).
- **Reports at a rate, arriving late,** as Tetera's virtual stage made them (50 a second, 5 ms late, kept in a track). They are faithful to a serial link, but a move's end would show only at the next report, so its times would be exact only to a report's period. Dropped: the HAL's readings are the stage's own.
- **An error on each move, lost steps and creep,** as Tetera's `StageErrors` and microscope's drift had them. They are left for P3.08's drift. Play, the part that backlash work needs, is here.
- **Travel from zero, as Tetera's.** The stage would start in a corner, with z unable to go below focus. The travel is about the origin instead.
- **The GPU found by the simulator's crates themselves,** a device detected as the first specimen or camera is made. Rejected: on a machine with a GPU, every test that makes a camera would draw on the device, against the rule that unit tests never touch one. Their frames would also differ from what they expect by a count. The host installs it instead (27).
- **The specimen's views resampled on the device,** its tile cache kept there, as Tetera's were. That would save each frame's resampling on the host and its upload, a depth group at a time. Left for later: the views are the CPU's, as P1.02 made them.
- **Home at an end of the travel, as a real grblHAL's.** Homing would take the stage far from focus, and the suite's homings would take seconds. Home is the origin, by default, and the settings can move it.
