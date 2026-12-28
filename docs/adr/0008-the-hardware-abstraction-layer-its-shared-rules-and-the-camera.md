# ADR-0008: The hardware abstraction layer: its shared rules, and the camera

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.08
- **Amended:** 2026-12-21, after M0's wave 2. Rules 2, 3, 7 and 8 take in how P0.08b applied them ([ADR-0024](0024-the-stage-illumination-and-objective-in-the-hal.md#how-this-half-applies-adr-0008)), as the orchestrator agreed while both halves were written
- **Amended:** 2026-12-22, by P0.14. Rule 3's `Problem` is one type for every kind; rule 7's suites take their safety net; rule 9 gives each device a way to its own type, as the orchestrator asked for M1's simulators; and the camera takes in what P0.05's two SDKs and TUCam showed ([What P0.14 changed](#what-p014-changed))
- **Amended:** 2026-12-25, by P0.01, after P2.03. Of the alternatives, vendor features as text: ADR-0025 types the values inside `GenicamSdk` too, as Vimba X's calls are typed and GenApi gives pylon each node's type
- **Amended:** 2026-12-27, by P2.27, as a real camera keeps the camera's contract ([ADR-0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md)): which frames a live change reaches; the capabilities may change with a vendor feature; what a camera keeps through its power is offered read-only; and `Stamps::Camera` drifts

## Context

Every device the instrument drives sits behind the HAL, `crates/tetera-hal`. Each kind of device has one trait, and the same trait is implemented by:

- a fake, for tests;
- the simulator (plan §2.4);
- each driver;
- and a bridge, should a device ever be driven from another process.

There are three cameras: the Tucsen MIChrome 20 on TUCam, Basler on pylon, and Allied Vision on Vimba X. There is one stage, on grblHAL.

Tetera's HAL (its P1.09a and P1.09b, its ADR-0013) is the start, ported. Here it is written in two halves at once: the camera in P0.08, and the stage, illumination and objective in P0.08b (ADR-0024). So the rules the halves share must be exact before either is written against the other. P0.14 freezes both at `1.0.0-alpha.1`, and a change after that follows plan §7.5. A wrong rule costs a phase to undo.

## Decision

### The rules both halves share

1. **A method that starts work returns at once.**
   - `wait(&self, timeout: Duration, cancel: &Cancel) -> Result<T>` blocks until that work has ended, and gives the device's state then. With no work under way, it returns at once.
   - `timeout` is measured on the device's own `Clock`. Past it, the error is `Timeout`. `cancel` ends the wait early with `Cancelled`.
   - Every other call that blocks for the device takes the same pair: the camera's `snap(timeout, cancel)`.
2. **Errors are `tetera_core::Error`, and their kind says what the caller can do:**
   - **`InvalidArgument`:** the request must change. It covers a setting the capabilities refuse, and a call the configuration doesn't allow, such as a trigger on a free-running camera. It changes nothing.
   - **`Busy`:** the request is right, but the device is doing something that must end first: it is streaming, moving, or its pool is in use.
   - **`NotFound`:** a name the device doesn't know, such as a vendor feature, a light's channel or a turret's objective. A value out of range is `InvalidArgument` instead.
   - **`Hardware`:** a fault, or a device that has gone. Every call that needs the device answers so until it is back, while `capabilities()` and the last configuration still read.
   - **`Timeout` and `Cancelled`:** from `wait` and the calls like it.
3. **One check for a configuration.**
   - `XCapabilities::check(&config)` is the only check, and every implementation calls it before it applies anything.
   - It names every problem, each as `<setting>: <why>`, joined by `; `, in an `InvalidArgument` error.
   - `XCapabilities::problems(&config)` gives the same problems as a list of `Problem { setting, message }`, so that the app can mark each field. `Problem` is the shared `problem::Problem`, one type for every kind of device, and `problem::refuse` makes the error from a list.
   - The setting is named by its path in the configuration: a field, such as `exposure` or the backlash's `x`, or a place in a list, such as `positions[1].numerical_aperture`. A command's own check names its argument instead, such as the stage's `speed` or a flash's `duration`.
4. **Events.**
   - Each device gives its events through `subscribe() -> Receiver<E>`, from the shared `event::Events`. A subscriber that has gone is dropped.
   - An event that marks a moment, such as a disconnection or a reconnection, carries `at: Timestamp`, from the device's clock.
5. **Values.**
   - A range is the shared `span::Span`, with both ends included.
   - Capabilities, configurations and events serialise with serde and derive `JsonSchema`.
   - A duration serialises in ms (`tetera_core::units::ms`).
   - Enums are `snake_case`, and tagged by `kind`, `event` or `type`.
6. **Fakes.**
   - A fake is made by `FakeX::new(clock: Arc<dyn Clock>, …)`, and takes its faults through `inject(&self, fault: XFault)`.
   - All of a fake's time comes from its clock. It paces its work with `Clock::wait_until` and a `Cancel` that its stop, or its drop, cancels.
   - So a test on a `ManualClock` drives it step by step, and asserts no wall-clock time.
7. **Contract suites.**
   - A suite is a public `all(make: &dyn Fn() -> Box<dyn X>, net: Duration)`, plus its named checks. Each check is a `pub fn name(device: &dyn X)` that panics with what went wrong; a check that waits takes the net too, `pub fn name(device: &dyn X, net: Duration)`.
   - **A suite runs on the device's own time.** It holds only the device, so it can't advance a clock. In tests, the suites run on fakes built with a `SystemClock`. Each fake's own tests drive it with a `ManualClock`, deterministically.
   - **No check sleeps a fixed time.** A positive check waits for its condition with the safety net it is given, `net`, and fails past it. It waits either through the device's own `wait(net, cancel)`, or on a channel's `recv_timeout(net)`, or by polling the condition on a `SystemClock`. It never calls `Instant::now`.
   - **The net is the caller's.** `contract::WAIT`, 10 s, is the net for a device that keeps its rules. A device whose work takes longer, such as a real stage homing, is given more. A device flawed on purpose is given less, where its check fails by waiting, so that its test fails in half a second, not in ten. The net is a safety net, not a measure: no check asserts how long anything took.
   - **A negative check, that nothing more happens, is made at a point the trait promises, never over a span of time:**
     - the camera's: once `stop` has returned, nothing more is delivered, and the sink is released;
     - the stage's, the light's and the turret's (ADR-0024): once any `wait` has returned the device's state, the events up to it have been sent, a fresh reading equals it, and nothing says the device moves after the event that says it stopped, until a call starts more work. `halt` and `stop_jog` only start the stage stopping. A refused call, or halting a still stage, sends no event.
   - Each check has a device flawed on purpose that fails it, in the module's tests.
8. **Names follow the spec where it differs from Tetera:**
   - the stage's stop is `halt` (Tetera's `stop`). A stage that has gone has no state of its own: as rule 2 says, every call that needs it answers `Hardware`, and the events `Disconnected` and `Reconnected` say when it went and came back, as the camera's do;
   - the objectives are an `ObjectiveTurret` (Tetera's `ObjectiveMount`).

   The camera keeps Tetera's `stop`, since a stream stops where a move halts.

9. **A device as its own type.** Each of the four traits has `as_any(&self) -> Option<&dyn Any>`, which gives `None` unless the implementation offers it, as `Some(self)`.
   - **What it is for:** a crate that knows a kind reaches what is that kind's own: a simulator's controls, such as its specimen, its faults and its ground truth, or a driver's own features. The host and a factory's `Setup` hold devices only as the traits, so this is the one way there.
   - **Never for what the HAL already says.** A caller that wants a position, a state, a setting, an event or a vendor feature the trait gives uses the trait, so that every device of the kind serves it: the fake, the simulator and each driver alike. A need the traits don't meet, that more than one kind of device would share, is an amendment to a trait under plan §7.5, not a downcast.
   - **Who offers it:** each fake, so that a test reaches its `inject` through the trait object a host holds; the simulators, for their controls; a driver, for features of its own. The manual light and turret don't. A device that wraps another, as the suites' flawed devices do, hides the other's type unless it passes `as_any` on.

### The camera

- **What a camera can do** is `CameraCapabilities`:
  - its modes, each with its size, its `ModeField` (`Full`, `Binned` or `Cropped`), its pixel formats, and its pixel's size. Each format, a `ModeFormat`, has its fastest rate and the exposures it takes;
  - the binnings beyond the modes, and how they make a pixel of its sites, `BinningMode` `Sum` or `Average`: one way at least if it bins, none if it doesn't;
  - the ROI's steps (`RoiSteps`: the corner's step, the size's step and the least size);
  - the gain, if it has one, the white balance and the frame rate, each a `Stepped`, which is a `Span` and an optional step, as each format's exposures are;
  - the automatic settings it offers (`Off`, `Once`, `Continuous`);
  - its triggers;
  - where its frames' times come from, `Stamps` `Camera` or `Arrival`.

  A pixel format is core's `PixelFormat`, which carries the bit depth and the Bayer pattern. It is the format that reaches the sink: a driver unpacks a packed format, such as GenICam's `Mono12p`, and offers RGB where a camera gives both RGB and BGR. The gain and the white balance are factors, as `FrameMeta`'s gain is.
- **Exposures hang on the mode and the format.** A sensor read out in rows, as TUCam's is, exposes in steps of a row's time, from one row's time, and its mode and bit depth set that time. So each `ModeFormat` has its own `exposure_ms`, and the check and the rounding use the configuration's.
- **A gain is a factor, or there is none.** A camera whose gain is in units of its own, with no factor known for each, has `gain: None` and gives its gain as a vendor feature until its factors are measured. A camera without a gain is configured with `gain: None`, and its frames' gain is 1.
- **The binning's mode** counts only while a configuration bins: `CameraConfig::binning_mode` is then one of the camera's.
- **Rounding is the HAL's.** `CameraCapabilities::rounded` puts the exposure, gain, white balance and frame rate each on its nearest step within its range. Every camera applies a configuration rounded so, and reads back what it applied: what `config()` gives is what the frames were taken with. An exposure's range is compared as durations, to the nanosecond, so that an end such as TUCam's 0.0184 ms holds exactly.
- **Live changes.** While streaming, `configure` may change the exposure, gain, white balance, frame rate and automatic settings. These are what `CameraConfig::same_stream` leaves out. A change of mode, format, binning, the binning's mode while binned, ROI or trigger is `Busy`. A live change reaches the frames whose exposure begins after `configure` returns; a frame whose exposure began before may have either setting, and be labelled with either (ADR-0038).
- **Streaming.**
  - `start(sink)` streams frames from the camera's own `FramePool` into a `FrameSink`. A sink is any `Fn(Frame)`, and it must not block.
  - A sink that keeps its frames empties the pool, and the camera drops frames with `NoBuffer`.
  - **`stop` is a promise:** once it returns, no frame is delivered, and the camera holds no clone of the sink. Stopping a camera that isn't streaming does nothing.
  - `snap(timeout, cancel)` takes one frame as configured, and is `Busy` while streaming.
- **The trigger** is `FreeRun` or `Software`. `trigger()` starts one frame while streaming on a software trigger.
- **Automatic settings.** An exposure or white balance run `Once` settles over the next frames. It is then held, and reads `Off` again, the camera emits `Settled`, and `wait` returns. `Continuous` adjusts frame after frame.
- **Vendor features** are the settings the HAL doesn't model: GenICam's features, and Tucsen's processing.
  - Each is a `Feature` with a typed `FeatureKind` (`Bool`, `Integer`, `Number`, `Choice` or `Text`), whether it is writable, and whether it may change while streaming.
  - `Feature::schema()` gives its JSON Schema, from which the app draws its settings panel.
  - `Feature::check` refuses a value outside its kind, as `InvalidArgument`.
  - Setting one can change the capabilities, so a client that keeps them reads them again after `FeatureSet` (ADR-0038).
  - What the camera keeps through its power is offered read-only, or not offered (ADR-0038).
- **Its events** are `CameraEvent`: `Configured`, `Settled`, `FeatureSet`, `Started`, `Dropped` (with a count and a `DropReason`), `Stopped`, `Disconnected`, `Reconnected` and `Error`.
- **A frame's metadata** is core's `FrameMeta`:
  - its `roi` is the frame's region in the sensor's sites, which `CameraCapabilities::sensor_region` gives: a binned mode scales the ROI by its binning, and a cropped mode shifts it by its region;
  - `seq` counts every frame the camera numbered, so a gap is `dropped_before` on the next frame;
  - its times are always on the HAL's clock. A camera that stamps its frames in ticks of its own, at a rate the driver knows, has `Stamps::Camera`: the driver maps the ticks to the clock once, at the start, and keeps the camera's spacing, so its times drift as the camera's clock does (ADR-0038). One that stamps nothing, or stamps every frame 0, has `Stamps::Arrival`: the driver takes when each frame came, less the frame's time.

### What P0.14 changed

P0.14 checked the camera's half against P0.05's spikes on pylon's emulator and Vimba X's simulator, and against TUCam as Tetera measured it ([the walk-through](../hal-walkthrough/camera.md#checked-against)). Before it:

- the exposure's range was the camera's, `CameraCapabilities::exposure_ms`. TUCam's least exposure and its step are a row's time, which its mode and bit depth set, so the range moved into each `ModeFormat`;
- the gain was a `Stepped` every camera had. Vimba X's simulated cameras have none, and TUCam's steps have no known factor, so it is an `Option`, and a configuration's gain an `Option<f64>`;
- binning had no mode. pylon offers `Sum` and `Average`, which differ fourfold at 2 × 2, so `BinningMode` was added to both;
- nothing said where a frame's times came from. pylon's emulator stamps every frame 0, and Vimba X's simulator in ticks of a rate no feature gives, so `Stamps` was added;
- the camera's `Problem` and the stage's were two types of one shape. They are `problem::Problem` now.

What needed no change: packed formats, which a driver unpacks; BGR and YCbCr, which a driver leaves out, offering RGB; `max_fps`, which a driver reads where its SDK gives it (Vimba X's `AcquisitionFrameRate`'s most, per format) or works out; and pylon's numbers written as text in forms of its own, which the driver reads with PylonC's typed calls.

## Consequences

- **The fake passes the suite** at 30 and 1,000 frames a second, on the system's clock, and so do fakes shaped as pylon's emulator, two of Vimba X's simulated cameras and the MIChrome 20, built with `FakeCamera::with_capabilities` (`tests/camera_shapes.rs`): the suite asks nothing of a camera that it lacks. The fake's own behaviour is tested frame by frame on a `ManualClock`. The simulator (P1.13) and each driver (M2) run the same suite in their own tests.
- **Every driver rounds as the HAL does,** and sets the step it chose. It doesn't leave the rounding to the SDK, so that `config()` and the frames agree even where the SDK rounds otherwise, such as TUCam's gain, which is cut to the step below.
- **Disconnection needs a watchdog** in every driver, since TUCam says nothing when it is unplugged ([the walk-through](../hal-walkthrough/camera.md)).
- **TUCam's gain is a vendor feature** until each of its 240 steps' factors is measured on a flat field, on the camera: P0.04's, or M2's. Then the driver offers the factors as the HAL's gain, and the feature goes.
- **What waits for the camera:** TUCam's columns of the walk-through are Tetera's measurements, not this phase's. P0.04, once the MIChrome 20 is attached, checks them, and what it finds reaches the HAL at P2.00 under plan §7.5.
- **A hardware trigger, chunk data, sequencers and user sets** stay vendor features, or nothing, until a later ADR models them.
- **`Stepped` stays the camera's.** The stage's ranges are `Span`s, and its resolution a tolerance; the light's level is a `Span`. Nothing else wants a step.
- **Simulators reach each other, and are reached, through rule 9.** P1.13's simulated camera reads the simulated stage's true position from the stage its `Setup` gives, and P1.25's simulation Thing reaches each simulator's controls, without either building the simulators inside its own crate, as Tetera did. A device that wraps another must pass `as_any` on for this to reach through it.

## Alternatives considered

- **`configure` always `Busy` while streaming,** as Tetera's was. Rejected: GenICam cameras keep their exposure and gain writable while grabbing, and a stop and start costs TUCam 0.5 to 0.6 s. Stopping for each change would cost the live view that much at every touch of a slider. Whether TUCam takes them while capturing is M2's to check; where it can't, its driver stops and starts itself.
- **`wait(timeout)` without a `Cancel`,** as Tetera's was. Rejected: a job's cancel must end a wait at once, not at its timeout.
- **Vendor features as text,** as microscope's were. Rejected for the HAL: the app needs each feature's type and range to draw its panel. Text was to stay inside `GenicamSdk`, where the SDKs want it; ADR-0025 types the values there too, as Vimba X's calls are typed and GenApi gives pylon each node's type (P2.03).
- **An `External` trigger,** as Tetera had. Left out: none of the three cameras is wired to one. It is a vendor feature until a later ADR adds it.
- **A gain in each camera's own units,** with its capabilities saying which (the walk-through's gap 4). Rejected by P0.14: one gain should mean one thing across cameras, as `FrameMeta`'s does, and a frame's gain would mean nothing without its camera. A camera whose factors aren't known has no HAL gain, and its gain is a vendor feature meanwhile.
- **An exposure range for each mode and the camera's,** whichever is narrower. Rejected: TUCam's step changes with the bit depth too, so the range is the format's.
- **A camera's tick rate in its capabilities,** so the frame's time could be worked out above the driver. Rejected: `FrameMeta`'s times are already on the HAL's clock, and only the driver can map ticks to it. `Stamps` says how good the times are.
- **A suite's net as a constant,** `WAIT`, as before P0.14. Rejected: a flawed device's test waited out 10 s where its check failed by waiting, three times in the job service's suite alone, and a real device may need longer.
- **The way to a device's own type on `tetera_workflow_api::Device`,** the enum a provider makes, keeping the concrete `Arc` beside the trait object. Rejected by P0.14: it would change the variants every provider builds, and it would reach only who holds a `Device`, not the trait objects that `Devices`, a factory's `Setup` and a workflow's context give.
- **`as_any` giving an `Arc<dyn Any + Send + Sync>`,** so that a holder could keep a device as its own type. Not taken: a holder keeps the trait object and reaches through it each time, and a simulator whose controls must outlive the call can hand out a handle of its own.
