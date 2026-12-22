# ADR-0008: The hardware abstraction layer: its shared rules, and the camera

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P0.08
- **Amended:** 2026-12-22, after M0's wave 2. Rules 2, 3, 7 and 8 take in how P0.08b applied them ([ADR-0024](0024-the-stage-illumination-and-objective-in-the-hal.md#how-this-half-applies-adr-0008)), as the orchestrator agreed while both halves were written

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
   - `XCapabilities::problems(&config)` gives the same problems as a list of `Problem { setting, message }`, so that the app can mark each field.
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
   - A suite is a public `all(make: &dyn Fn() -> Box<dyn X>)`, plus its named checks. Each check is a `pub fn name(device: &dyn X)` that panics with what went wrong.
   - **A suite runs on the device's own time.** It holds only the device, so it can't advance a clock. In tests, the suites run on fakes built with a `SystemClock`. Each fake's own tests drive it with a `ManualClock`, deterministically.
   - **No check sleeps a fixed time.** A positive check waits for its condition with a safety net of `WAIT` (10 s), and fails past it. It waits either through the device's own `wait(timeout, cancel)`, or on a channel's `recv_timeout(WAIT)`, or by polling the condition on a `SystemClock`. It never calls `Instant::now`.
   - **A negative check, that nothing more happens, is made at a point the trait promises, never over a span of time:**
     - the camera's: once `stop` has returned, nothing more is delivered, and the sink is released;
     - the stage's, the light's and the turret's (ADR-0024): once any `wait` has returned the device's state, the events up to it have been sent, a fresh reading equals it, and nothing says the device moves after the event that says it stopped, until a call starts more work. `halt` and `stop_jog` only start the stage stopping. A refused call, or halting a still stage, sends no event.
   - Each check has a device flawed on purpose that fails it, in the module's tests.
8. **Names follow the spec where it differs from Tetera:**
   - the stage's stop is `halt` (Tetera's `stop`). A stage that has gone has no state of its own: as rule 2 says, every call that needs it answers `Hardware`, and the events `Disconnected` and `Reconnected` say when it went and came back, as the camera's do;
   - the objectives are an `ObjectiveTurret` (Tetera's `ObjectiveMount`).

   The camera keeps Tetera's `stop`, since a stream stops where a move halts.

### The camera

- **What a camera can do** is `CameraCapabilities`:
  - its modes, each with its size, its `ModeField` (`Full`, `Binned` or `Cropped`), its pixel formats with their fastest rate, and its pixel's size;
  - the binnings beyond the modes;
  - the ROI's steps (`RoiSteps`: the corner's step, the size's step and the least size);
  - the exposure, gain, white balance and frame rate, each a `Stepped`, which is a `Span` and an optional step;
  - the automatic settings it offers (`Off`, `Once`, `Continuous`);
  - its triggers.

  A pixel format is core's `PixelFormat`, which carries the bit depth and the Bayer pattern. The gain and the white balance are factors, as `FrameMeta`'s gain is.
- **Rounding is the HAL's.** `CameraCapabilities::rounded` puts the exposure, gain, white balance and frame rate each on its nearest step within its range. Every camera applies a configuration rounded so, and reads back what it applied: what `config()` gives is what the frames were taken with. An exposure's range is compared as durations, to the nanosecond, so that an end such as TUCam's 0.0184 ms holds exactly.
- **Live changes.** While streaming, `configure` may change the exposure, gain, white balance, frame rate and automatic settings. These are what `CameraConfig::same_stream` leaves out. A change of mode, format, binning, ROI or trigger is `Busy`.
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
- **Its events** are `CameraEvent`: `Configured`, `Settled`, `FeatureSet`, `Started`, `Dropped` (with a count and a `DropReason`), `Stopped`, `Disconnected`, `Reconnected` and `Error`.
- **A frame's metadata** is core's `FrameMeta`:
  - its `roi` is the frame's region in the sensor's sites, which `CameraCapabilities::sensor_region` gives: a binned mode scales the ROI by its binning, and a cropped mode shifts it by its region;
  - `seq` counts every frame the camera numbered, so a gap is `dropped_before` on the next frame.

## Consequences

- **The fake passes the suite** at 30 and 1,000 frames a second, on the system's clock. Its own behaviour is tested frame by frame on a `ManualClock`. The simulator (P1.13) and each driver (M2) run the same suite in their own tests.
- **Every driver rounds as the HAL does,** and sets the step it chose. It doesn't leave the rounding to the SDK, so that `config()` and the frames agree even where the SDK rounds otherwise, such as TUCam's gain, which is cut to the step below.
- **Disconnection needs a watchdog** in every driver, since TUCam says nothing when it is unplugged ([the walk-through](../hal-walkthrough/camera.md)).
- **The walk-through's gaps are P0.14's** to fold in:
  - TUCam's gain has no known factor;
  - TUCam has no automatic run `Once`;
  - a hardware trigger isn't modelled;
  - pylon's and Vimba X's names are to be checked against P0.05's tables.
- **`Problem` stays in `camera.rs`,** as the orchestrator decided on 2026-12-22. The stage's half gives its devices a problem type of the same shape, so that neither half depends on the other while both are written. P0.14 merges the two into one shared type. `Stepped` is the camera's too, until P0.14 shows whether the stage wants it.

## Alternatives considered

- **`configure` always `Busy` while streaming,** as Tetera's was. Rejected: GenICam cameras keep their exposure and gain writable while grabbing, and a stop and start costs TUCam 0.5 to 0.6 s. Stopping for each change would cost the live view that much at every touch of a slider. Whether TUCam takes them while capturing is M2's to check; where it can't, its driver stops and starts itself.
- **`wait(timeout)` without a `Cancel`,** as Tetera's was. Rejected: a job's cancel must end a wait at once, not at its timeout.
- **Vendor features as text,** as microscope's were. Rejected for the HAL: the app needs each feature's type and range to draw its panel. Text stays inside `GenicamSdk`, where the SDKs want it.
- **An `External` trigger,** as Tetera had. Left out: none of the three cameras is wired to one. It is a vendor feature until a later ADR adds it.
- **A gain in each camera's own units.** Kept a factor, for now, as `FrameMeta`'s is, so that one gain means one thing across cameras. TUCam's conversion is P0.14's question.
