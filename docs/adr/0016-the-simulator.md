# ADR-0016: The simulator

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.01, with what P1.02 and P1.13 decided, each named; P1.22 amends it for the GPU, P3.08 for the calibration conditions, and P3.13 for the simulator's light
- **Amended:** 2026-12-23, by P1.22. The simulator draws on the GPU once the server installs it there, each kernel held to its CPU twin (decisions 27 to 30, On the GPU)
- **Amended:** 2026-12-28, by P3.08. The conditions a real instrument has, for calibration to find, each off by default and drawn on both renderers, with their truths in the `simulation` Thing; the camera images where a simulated stage's carriage truly is (decisions 31 to 43, The calibration conditions; 26 resolved)
- **Amended:** 2026-12-28, by P3.13. A light for the simulated instrument, `sim-light`, beside the camera in `tetera-sim-camera`, which starts on at full, so that the camera draws in it what it draws without one, and off draws its dark signal alone (decisions 44 to 47, The simulator's light)

## Context

Until the devices come, the simulated instrument is the instrument (plan §4.3, ADR-0002): every test, the dev server and the app run on it. It stays after them, as the instrument the tests and the dev server use.

M1's first wave writes it in three crates, side by side:
- **`tetera-sim-stage`,** the stage (P1.01);
- **`tetera-sim-sample`,** the specimens on the slide (P1.02);
- **`tetera-sim-camera`,** the camera that draws the slide under the stage (P1.13).

Later phases build on them. P1.22 renders on the GPU, P1.25 serves the simulation's controls as a Thing, P3.08 adds tilt, vignetting, dust and drift, and P3.13 a light to switch off.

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
    - **P3.08 decided it** (36). The camera images a simulated stage's truth, which it reaches through `as_any` by the layers' edge from `tetera-sim-camera` to `tetera-sim-stage`, read when the frame's start and end are read. Any other stage, grblHAL's driver or a library's, it reads through `Stage::reading`, as before.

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

### The calibration conditions (P3.08)

31. **Each condition is off by default,** and off, the simulator draws what it drew before, to the bit: every earlier test and baseline keeps its images.
    - A condition is turned on through its device's settings, as Checkpoint C's configuration does. Each is a top-level setting of its provider's, which stays at version 1: a stored file without the setting takes its default.
    - Each provider's panel gathers them at its end, in a section of their own, "Conditions, for calibration". It isn't folded: the app draws a fold as an accordion whose items the settings view's tests take for its own section.
32. **The camera's mount:** a turn θ, from −180° to 180°, and a mirror, before the turn, that runs the image's columns the other way.
    - A pixel's offset (u, v) from the sensor's middle looks at M·(u, v) on the slide, with M = R(θ)·F, and F = diag(−1, 1) if mirrored, else the identity.
    - The frame's path is walked a step across and a step down, each a turned vector, so every pixel's site is turned as a whole. Upright, the path is the old one.
33. **The objectives' true magnification is the nominal times one factor,** for every objective, as Tetera's 10× was ×0.988. A pixel is the site's pitch over the true magnification. The objective's own settings, and what the HAL reports, stay nominal: the factor is what calibration finds.
34. **The sensor's fixed pattern and crosstalk are settable,** P1.13's model's own (23): each site's offset and response, the share of hot sites and their dark current, and the mosaic's 3 × 3 crosstalk, a row for each colour of the mosaic. Off, the pattern draws nothing and the crosstalk is the identity.
35. **Dust,** each speck a Gaussian shadow that stops a share of the light at its middle:
    - **On the optics:** up to 16 specks, seeded, fixed on the sensor's sites. The light at each pixel is multiplied by their shade at the pixel's middle site, so they stay put as the stage moves.
    - **On the slide:** specks a mm², seeded in cells of the slide, moving with it. They are a wrapper of the specimen, `Dusted`, so both renderers draw them as they draw the specimen. Each is blurred by a pixel's box, as a Gaussian of σ² = r² + p²/12, keeping its shadow's area.
36. **The camera images where a simulated stage's carriage truly is** (resolving 26): its play and conditions and all, through `as_any`, with the layers' edge from `tetera-sim-camera` to `tetera-sim-stage`. Any other stage is read through the HAL, as before.
    - At rest on the defaults, the truth is the reading, so the images are as they were.
    - During a move, the truth runs continuously while the reading takes whole steps, at most half a step apart.
    - **Through the server too.** The assembly gives the camera the stage itself, before it puts the stage in its frame (`tetera-server`'s `assembly::framed`), and `FramedStage`'s `as_any` gives the stage's own, so either way the camera finds the simulated stage. A kit test sees it image the carriage where the reading differs.
37. **The focus drifts** at a rate, µm a minute, on the camera's clock from when the camera is made. The z in focus rises by the rate times the minutes, so a `ManualClock` drives it.
38. **The stage's end of travel is a flexure stage's:** the carriage stops at the end with no alarm, while the motors count on and the reading goes with them. Coming back, the carriage leaves the end once the count passes it again.
    - The end lies within the travel, and the home and the start within the end.
    - It is applied after the play, as a drive stretched against the end gives back what it took, so the motors' count stays true.
39. **An axis that runs the other way,** z among them, moves its carriage against its count, about its home: the carriage is at home − (count − home). The reading is unchanged, so the reversal is what calibration must find.
40. **The stage creeps,** each axis at a rate in µm a minute, as its motors count, on its clock from when the stage is made.
    - A homing finds where the carriage is, so the creep starts again from the homing's end. A homing cut short finds nothing, and the creep goes on.
    - The carriage is found in that order: the count crept, then held at its end, then turned about its home.
41. **The calibration targets are Tetera's,** flat on the slide, as specimens of `tetera-sim-sample`:
    - a stage micrometer: lines 10 µm apart and 1 µm wide, across and down, reaching 1 mm either way of its centre;
    - a colour chart: 24 patches of 150 µm, 180 µm apart, 6 across and 4 down, each its colour's transmittance.
    - A kernel draws them on the GPU, its twin on the CPU, each blurred by a pixel's box as a Gaussian of σ = p/√12. Tetera's checkerboard is left out.
42. **The `simulation` Thing's `truths`** gives each condition's truth: the camera's, each axis's, the slide's surface, the target's lines or patches, and the matrix from the image's pixels to the stage's move, −p·D·M, D being the axes that run the other way. All are in the stage's own coordinates, µm, as the camera and stage truths are.
43. **The GPU draws each condition as the CPU does,** within the twins' bounds (29). The turned path and the optics' dust are drawn in `field.cu`; the slide's dust is the specimen's; the targets are drawn in `targets.cu`.
    - Each new kernel's work has a fault behind `TETERA_BROKEN` (30): the dust's radius doubled, the micrometer's lines half a pitch off, and the chart's patches shifted.
    - The turned path is run under the existing faults, which catch it.

### The simulator's light (P3.13)

44. **A light of its own, `sim-light`,** which `tetera-sim-camera`'s `register` installs beside `sim-camera`: Tetera's simulated light, kept on the HAL's manual light. It has one channel, `transmitted`, dimmable, its colour temperature from 2,700 to 6,500 K or unset. It doesn't flash, and it passes the HAL's illumination suite.
45. **It starts on, at full, its colour temperature unset.** The camera follows the instrument's light as P1.13 made it: its own light at the channel's level, none while the channel is off, and its own colour where the channel sets none (`Light::as_set`).
    - So a server with the light draws what one without it draws, to the bit, until the light is changed.
    - Off, the camera's frames are its sensor's dark signal alone: its offset, dark current and noise, with the fixed pattern where it is on (34).
46. **What the light gives stays the camera's to say.** Its brightness, colour and evenness are the camera's settings (P1.13), so the light's provider has no settings: the light is a switch and a dimmer, as a real instrument's is to its camera. Tetera's light turned its state into the field's light itself. Here the camera does that for any light, so that part isn't ported.
47. **The host makes it before the camera** (`Role::ORDER`), and the camera's provider finds it among the devices made before it: its first channel, unless the camera's settings name another. A configuration names it as it names any device, `illumination = "sim-light"`, where a light is wanted.

## Consequences

- **A test on a `ManualClock` sees every move take exactly its time,** and every fault come when it is asked for.
- **The suite runs on the stage in real time,** on its defaults, from an alarm, and with play and coarse steps, in about three seconds each.
- **On the simulated stage, the controller's soft-limit alarm comes only on demand.** A real stage meets it when its controller's travel disagrees with the driver's settings. The simulated one shows how the HAL sees it, so the stage Thing and the app can be tested against it.
- **Its readings come at once, exact.** A grblHAL driver's readings are a status report's, up to 200 ms old at 5 Hz. The driver's own tests cover that, not the simulator's.
- **The simulated instrument starts near focus,** with z free either side, and homing takes it back there.
- **With no play by default,** the truth and the report differ only within a step. M3's backlash work sets play in the stage's settings.
- **A frame drawn on the GPU is its CPU twin's within a count, not to the bit.** A test that compares frames from the two holds them to that bound. A test that compares a frame with an earlier one compares within one renderer: each repeats exactly from its seed and its number.
- **On the simulated instrument, the images show the stage's play,** since the camera images its carriage (36). Backlash work sees it, as on a real stage. On the defaults, with no play, nothing changes.
- **Calibration is tested against a truth it can't read through the HAL.** The workflows see the devices as any devices; their tests read `truths`, or the simulators' own types, to check what was found.
- **One factor for every objective** means a test of the turret's objectives finds the same error in each. A real turret's objectives differ, so a calibration that keeps one magnification for each is tested only on one value.
- **The simulated instrument takes darks once it has the light,** as a real one does: off, its camera sees none. Without the light, the camera is always lit, so a dark is refused there, as it should be.
- **With the light at full, nothing changes:** the frames of a server with it are those of a server without it, so a configuration can add it without changing any image a test compares.

## Alternatives considered

- **Soft limits that alarm where the HAL refuses.** The spec's "soft limits that raise an alarm", taken literally, would put a target beyond the travel into alarm. ADR-0024 and the HAL's suite refuse such a target as an invalid argument, with nothing moved and nothing said, so the alarm stays behind the HAL's check (9).
- **Reports at a rate, arriving late,** as Tetera's virtual stage made them (50 a second, 5 ms late, kept in a track). They are faithful to a serial link, but a move's end would show only at the next report, so its times would be exact only to a report's period. Dropped: the HAL's readings are the stage's own.
- **An error on each move, lost steps and creep,** as Tetera's `StageErrors` and microscope's drift had them. They are left for P3.08's drift. Play, the part that backlash work needs, is here.
- **Travel from zero, as Tetera's.** The stage would start in a corner, with z unable to go below focus. The travel is about the origin instead.
- **The GPU found by the simulator's crates themselves,** a device detected as the first specimen or camera is made. Rejected: on a machine with a GPU, every test that makes a camera would draw on the device, against the rule that unit tests never touch one. Their frames would also differ from what they expect by a count. The host installs it instead (27).
- **The specimen's views resampled on the device,** its tile cache kept there, as Tetera's were. That would save each frame's resampling on the host and its upload, a depth group at a time. Left for later: the views are the CPU's, as P1.02 made them.
- **Home at an end of the travel, as a real grblHAL's.** Homing would take the stage far from focus, and the suite's homings would take seconds. Home is the origin, by default, and the settings can move it.
- **A true magnification for each objective,** as Tetera's simulator kept one per objective. One factor (33) is a setting the panel can show in a line, and the calibration phases need one error to find.
- **The truth at the exposure's times** (`truth_at`), as 26 foresaw. The camera's clock is the stage's in the server, so the truth when the frame's start and end are read is the truth at those times. A test that gives the two their own `ManualClock`s drives each.
- **An end of travel that alarms,** as a grblHAL's hard limit would. The spec's stage is a flexure stage's, which stops against its end with nothing said; the alarm stays behind the soft limits (9).
- **The reversal about the origin.** About the home, the carriage stays where it is at the start and at each homing, and only the moves run the other way, as an axis wired backwards does.
- **A fault of its own for the turned path.** The bilinear fault already breaks every path the field walks, the turned one among them, and its test catches it there.
- **The camera's own light switched off through the `simulation` Thing,** with no device. The `illumination` Thing, the app's light controls and a dark's check would still see no light. A light in the illumination's role is what a real instrument has, and what they read.
- **The light starting off,** as Tetera's and the HAL's manual light do. Every server with it would be dark until the light was turned on, and its frames would differ from a server's without it.
- **The light's brightness and colour in its own settings,** as Tetera's light held its irradiance. The camera's settings already hold them (P1.13), and two settings for one thing could disagree.
