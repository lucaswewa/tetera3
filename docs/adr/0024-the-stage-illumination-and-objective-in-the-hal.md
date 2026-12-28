# ADR-0024: The stage, illumination and objective in the HAL

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.08b
- **Amended:** 2026-12-22, by P0.14: the problem type is shared, and the suites take their safety net, as ADR-0008 now says; and a homing halted is left in alarm, as grblHAL's documentation, read by P0.06, says its reset leaves one
- **Amended:** 2026-12-28, by P2.28, on the owner's word of 2026-12-27, "Change the contract": a stage that doesn't home, whose capabilities give no home, leaves alarm through `home`, where it stands. It changes the decision's "Only homing clears an alarm; the HAL never unlocks one without it" ([Decision](#decision)), and the consequence "After any disconnection, the stage is homed before it moves again, even if the controller kept its position" ([Consequences](#consequences)).

## Context

The HAL has one trait for each kind of device (plan §4.3). It was split by kind into two phases that run at once: P0.08 has the camera, and P0.08b the stage, the light and the objective turret. Both follow the rules [ADR-0008](0008-the-hardware-abstraction-layer-its-shared-rules-and-the-camera.md) records, which P0.08 made precise for both halves:

- methods that start work return at once; `wait(timeout, cancel)` blocks until it has ended and gives the device's state then, at once if nothing is under way, `Timeout` past `timeout` on the device's own clock, and `Cancelled` once `cancel` is;
- a setting the capabilities refuse is `InvalidArgument` and changes nothing; "not now" is `Busy`; a fault, or a device that has gone, is `Hardware` for every call that needs it, while its capabilities and last configuration still read;
- `XCapabilities::check` names every problem, as `<setting>: <why>` joined by `; `, and `problems` gives them as a list, each with its setting;
- events through `subscribe()`, from the shared `event::Events`, those that mark a moment, as a disconnection does, with `at` from `Clock::stamp`;
- ranges as `span::Span`; errors as `tetera_core::Error`; capabilities and settings with serde and `JsonSchema`;
- fakes on an `Arc<dyn Clock>`, with faults by `inject`, paced on the clock with a `Cancel` that stop or drop cancels;
- a contract suite as a public `all(make, net)` with named checks, that never waits for a set time: a positive check waits for its condition with the safety net it is given, 10 s for a device that keeps its rules, and a negative one is made at a point the trait promises.

Tetera's P1.09b had the stage, a catalogue of objectives and a manual light, with a fake and a suite for the stage alone. Tetera3 adds fakes and suites for the light and the turret, backlash compensation, a flash for a capture, and events for a stage that has gone and come back. The stage will be a grblHAL controller (plan §4.3, `tetera-grbl`), driven on grblHAL's simulator until it is connected. The light and the turret are manual on the instrument for now ([the walk-through](../hal-walkthrough/stage.md)).

## Decision

- **Three traits, `Stage`, `Illumination` and `ObjectiveTurret`,** each with its capabilities, its events, a fake with faults on demand, a manual device where the instrument has one, and a contract suite with a device flawed on purpose for every check.
- **The stage's states are grblHAL's:** idle, moving, jogging, homing and alarm. Only `home` clears an alarm. On a stage that homes, it homes it, and the HAL never unlocks one without homing it. On a stage that doesn't home, whose capabilities give no home, it takes the stage out of alarm where it stands, before it returns: idle, at the position it reads, which it can't vouch for, and a `State` event says so. Out of alarm, such a stage refuses `home`, as `InvalidArgument` (P2.28). A stage that goes says so in a `Disconnected` event, and every call that needs it fails as `Hardware` until it is back, its reading too, while `capabilities` and `backlash` still answer. When it comes back, a `Reconnected` event, it is in alarm, since it can't vouch for where it is. Both events carry `at`.
- **Moves:** `move_to` at a speed along its path, or as fast as it goes, each axis kept to its own fastest; `move_by` written once, from the reading; `jog` with a velocity, to the end of the travel along its line, until `stop_jog` or `halt`. `halt` and `stop_jog` start the stage stopping, as grblHAL's feed hold and jog cancel do, and `wait` gives its reading once it has. A homing halted is left in alarm, where grblHAL's reset leaves one, `ALARM:6`: it didn't finish, so the stage can't vouch for where it is, and `wait` says so as `Hardware` until it is homed again. The suite checks it, homing from farther away if a homing ends before its halt comes. A target, speed or velocity the capabilities refuse is refused before anything moves.
- **The point a stage promises:** once `wait` has returned a reading, the events up to it have been sent, and the stage stays as that reading says, sending no event of a motion, until a call starts another, or a fault or a disconnection comes. The suite checks there that a fresh reading is the same, and that nothing says the stage moves after the event that says it stopped; and that a refused call, or a halt of a still stage, says nothing at all. The light and the turret promise the same of their `wait`.
- **Settings are checked as the camera's are.** The stage's setting is its backlash, `StageCapabilities::check` and `problems`, by axis; the light's, a channel's `LightState`, by field; the turret's, the objectives it is given, by their path, `positions[1].numerical_aperture`. Each problem is the shared `problem::Problem`, `setting` and `message`, into which P0.14 merged this half's `stage::Problem` and the camera's. A channel or an objective it doesn't have is `NotFound`, as the camera's features are: a name it doesn't know, not a value out of range.
- **Backlash compensation approaches every target from one side.** Each axis has a signed overshoot. A move that would end against its side, or with less than the overshoot of travel its way, first goes that far past its target, then back. One shared function, `Backlash::path`, plans it, and every driver uses it, sending the two legs as one move. Jogs and homing aren't compensated. A controller's own compensation is kept off, so the two never add up.
- **The light:** channels, each on or off at a level from 0 to 1, with a colour temperature where it can be set. A flash for a capture is timed by the light: it starts and returns, `wait` waits for its end and gives every channel's state then, and the channel is set back as it was. A light set by hand refuses flashes.
- **The turret:** positions, each an objective with its magnification, numerical aperture, working distance and pixel size, selected by name. Whether it turns itself is in its capabilities; a turret turned by hand records what the user says. The objectives are a serde type with a check: whoever reads the instrument's configuration parses the file, and the HAL does no file I/O.
- **Time is the device's clock's.** The fakes work out where they are from the clock whenever they are read, so a test on a `ManualClock` sees them exactly; a thread for each timed piece of work also ends it on time, so events come without anyone reading. The suites run on the device's own time, as a real device has no other: they wait through its `wait`, or poll for what they wait for, and never sleep for a set time; nothing is watched over a span of time.

### How this half applies ADR-0008

ADR-0008's rules were written while both halves were, and this half reads them so. The orchestrator agreed all five on 2026-12-21, and after the wave amended ADR-0008's rules 2, 3, 7 and 8 to match. The parentheses say what each rule said before.

1. **A stage that has gone is no state of its own** (rule 8 says it has a state `Disconnected`). Under rule 2, as for the camera, every call that needs it answers `Hardware`, its `reading` too, while `capabilities` and `backlash` still answer. The events `Disconnected` and `Reconnected`, each with `at`, say when it went and came back, and a `State` event says it is in alarm.
2. **The promise is wider than rule 7's.** `halt` and `stop_jog` start the stage stopping. Once any `wait` has returned a reading, not only after a halt, its events have been sent, a fresh reading equals it, and nothing says the stage moves after the event that says it stopped. A refused call, or a halt of a still stage, sends no event at all. The light's and the turret's `wait` promise the same.
3. **A setting is named by its path, or by its argument** (rule 3 names a configuration's field). The backlash's are its fields, `x`, `y` and `z`, and a light state's, `level` and `colour_temperature_k`. The turret's objectives are a list, so a path names them, `positions[1].numerical_aperture`. The checks of a command name its argument: `x` for a target's coordinate, `speed`, `velocity`, a flash's `duration`, and `channel` for one the light doesn't have.
4. **A channel or an objective the device doesn't have is `NotFound`** (rule 2 doesn't list it), as the camera's `feature(name)` is: a name the device doesn't know, not a value it refuses.
5. **The light's `wait` gives every channel's state,** a `Vec<LightState>` in the order of its capabilities' channels: the device's state, as rule 1 asks.

## Consequences

- Every stage driver has the same jog geometry and backlash compensation, and the property tests check them once, for any travel.
- A grblHAL driver maps each method to its commands as the walk-through says; what P0.06's session shows otherwise, P0.14 amends.
- After any disconnection, a stage that homes is homed before it moves again, even if the controller kept its position. One that doesn't home is unlocked where it stands, through `home`, and moves again from a position it can't vouch for: the app's confirmation says it may be off (P2.28).
- A flash timed by the camera's exposure, a hardware strobe, isn't in the HAL yet: it needs the camera's trigger output, and amends both halves.
- One grblHAL controller driving both the stage and a turret's axis is a driver's matter, behind two traits; the HAL has no interlock between devices.
- The suites take real time on a real device, about a second each on the fakes. A device that never answers fails a check after its safety net, 10 s for a device that keeps its rules, not at once.
- A driver keeps the promise of `wait` by sending its events before `wait` returns, and by knowing what it has started: a `wait` just after `jog` waits for the jog, even before the controller says it is jogging.

## Alternatives considered

- **Compensation in a wrapper around any stage.** A move would be two of the inner stage's moves, so the wrapper would need a thread to start the second, and the stage would read idle between them. grblHAL queues both legs as one move.
- **Compensation on every reversal,** extra steps when an axis turns back, as some controllers do. Where it stops would depend on the axis's history, which jogs and homing change, and on knowing the backlash exactly. Approaching from one side needs only an overshoot at least as long as the backlash.
- **A `Disconnected` state, and a reading that still answers,** with where the stage was last. It was this ADR's first draft. The shared rules make a gone device `Hardware` for every call that needs it, as the camera is; a status display keeps the last reading it had, and the `Disconnected` event says when it went.
- **Checking that a still stage stays put over a span of its clock,** as this ADR's first draft did: a pause by another name, which a slow host stretches and a fast one shortens. The point the trait promises is exact.
- **Jogs along one axis,** as in Tetera. A velocity jogs along any line, as a gamepad's stick does, and `Velocity::along` is the one-axis jog.
- **The catalogue read from TOML by the HAL,** as in Tetera. It would bring `toml` and file I/O into a contract crate; the configuration reads it instead.
- **Flashes triggered by the camera,** now. Neither the camera's trigger output nor a light that takes one exists yet.
