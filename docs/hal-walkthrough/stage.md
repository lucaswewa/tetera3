# The HAL walk-through: the stage, illumination and the turret

Every method of `Stage`, `Illumination` and `ObjectiveTurret` (P0.08b, [ADR-0024](../adr/0024-the-stage-illumination-and-objective-in-the-hal.md)) is mapped here to grblHAL's commands, and to grblHAL's simulator. Each gap is named.

**Status: mapped from the documentation, and checked against P0.06's reading of it.** P0.06's session on grblHAL's simulator waits for the simulator, so this page is written from grblHAL's and grbl 1.1's documentation. On 2026-12-22, P0.14 checked it and the stage against what P0.06 read there (`docs/hardware/grblhal.md` and `docs/notes/P0.06.md`, on `p/0.06-grbl-probe` at `ea08aaf`), amended the HAL where the two differ, and froze the contracts at `1.0.0-alpha.1`. What only the session can show is marked **Check**, and listed in [For P0.14](#for-p014). Its findings come after the freeze, under plan §7.5.

Sources:
- **grbl 1.1's wiki**, which grblHAL follows unless it says otherwise: [Interface](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Interface), [Commands](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Commands), [Jogging](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Jogging);
- **grblHAL's core wiki:** [Additional or extended settings](https://github.com/grblHAL/core/wiki/Additional-or-extended-settings), [Additional G- and M-codes](https://github.com/grblHAL/core/wiki/Additional-G--and-M-codes), [Compatibility level](https://github.com/grblHAL/core/wiki/Compatibility-level);
- **grblHAL's simulator:** its [README](https://github.com/grblHAL/Simulator);
- **microscope's OPTIMA design** (the owner's, MIT): `cad/optima/outputs/grblhal-settings.txt` and `docs/misc/optima_motion_controller.md`, a planned controller with X, Y, a lift as Z, and an objective changer as A.

## How a grblHAL driver talks

- **Lines and real-time characters.** Each line the driver sends is answered `ok` or `error:N`. A few single characters skip the queue and act at once: `?` the status, `!` feed hold, `~` resume, `0x18` soft reset, `0x85` jog cancel.
- **The status report:** `<Idle|MPos:0.000,0.000,0.000|FS:0,0|…>`, with the state first. Its other fields: `WCO` the work offset, `Pn` the inputs (limits, probe, door), `Ov` the overrides. grbl 1.1 advises at most 5 reports a second.
- **Units.** grbl works in mm (`G21`) and mm/min. The HAL is in µm and µm/s, so the driver converts at the edge: 1 mm is 1,000 µm, and a speed of *v* µm/s is `F` = 0.06 *v* mm/min.
- **Machine coordinates.** The driver sends targets in machine coordinates (`G53`, valid with `G0` and `G1`), so work offsets never move the stage somewhere the HAL didn't send it. It reads `MPos`: `$10` sets the report to give it.
- **The simulator** speaks the same protocol over TCP when it is started with `-p <port>`, instead of on its stdin and stdout. So the driver's code is the same over TCP to the simulator as over a serial port to the controller. It runs "in approximate realtime", and its README calls it experimental. With `-p`, its stdin is free to trigger a feed hold, a cycle start or a limit switch.

## The stage

| Method | grblHAL | On the simulator | Gap |
|---|---|---|---|
| `capabilities` | From `$$`, read once when it connects: travel from `$130`–`$132` (mm), fastest speeds from `$110`–`$112` (mm/min), accelerations from `$120`–`$122` (mm/s²), and the resolution, 1,000 / `$100`–`$102` µm. `home` is set if bit 0 of `$22` enables homing. `model` is from `$I`. | The same `$$` and `$I`, from the build P0.06 records. | grblHAL's travel is a length from end to end, used only for soft limits; the HAL's is a span. Its sign comes from `$23`, the homing directions, and bit 3 of `$22` (the homed point as the origin). None of the pages P0.06 read says what `MPos` homing leaves, which way the travel runs from there, or whether the switch or the pulled-off point is zero: **check** on the simulator. |
| `reading` | `?`: `Idle` → `Idle`; `Run` → `Moving`; `Jog` → `Jogging`; `Home` → `Homing`; `Alarm` → `Alarm`; `Hold:1` and `Hold:0` → `Moving`, until a halt ends; grblHAL's `Run:1`, a hold waiting, and `Run:2`, probing, → `Moving`. Fields the driver doesn't know are ignored, as grblHAL asks. The position is `MPos`, in µm. `at` is when the driver received the report, by its clock. | The same states and fields. | `Door`, `Check`, `Sleep`, and grblHAL's tool change, have no HAL state: `Door` reads as `Alarm` with an error event, and the driver never enters the others. A reading is as old as the last report: up to 200 ms at 5 Hz. Disconnected, a reading is a `Hardware` error. |
| `move_to` | Checked against the travel by the driver first. Then `G53 G1 X… Y… Z… F…` at the speed asked; or `G53 G0 …` as fast as it goes. Each axis is kept to its `$110`–`$112`, and `F` is along the path, as the HAL's speed is. A compensated move is two lines, queued at once: the point past the target, then the target. Refused while not `Idle` (`Busy`), and in `Alarm` (`Hardware`). | The same lines; the moves take their time. | With soft limits on (`$20`), a target beyond the travel holds the feed and alarms, `ALARM:2`, keeping the position, so the driver must never send one: the HAL's own check comes first. At compatibility level 0, grblHAL answers the lines after an error with the same error, until a reset, a `$` command or an empty line clears it (P0.06): if a compensated move's first line is refused, its second is too, so the driver reads the two answers as one refusal, and sends an empty line before its next command. |
| `move_by` | The trait's default: the reading, then `move_to`. | As `move_to`. | None. |
| `jog` | `$J=G53 G21 X… Y… Z… F…`, to `StageCapabilities::jog_end`, at the limited speed. grbl takes a jog only in `Idle` or `Jog`. | The same. | grbl 1.1's wiki jogs continuously by streaming short jogs; the HAL sends one long jog to the end of the travel and cancels it. **Check** that a long jog stops promptly on `0x85`. grblHAL's `$40` keeps jogs within the travel for homed axes; the driver keeps them there itself. A jog past the soft limits would be refused, `error:15`, without an alarm. |
| `stop_jog` | `0x85`, jog cancel: a feed hold, and the jogs left flushed. It is ignored unless jogging. It returns once `0x85` is sent; `wait` gives the reading once a report says `Idle`. | The same. | grbl ignores a cancel sent just before the jog has begun; the driver sends it again if a report still says `Jog`. |
| `halt` | During a jog, `0x85`. Otherwise `!`, a feed hold, until the report says `Hold:0`, stopped; then `0x18`, a soft reset, which flushes the queue. grbl 1.1 keeps the position across a reset while still, and alarms after one in motion, so the order matters. During homing, `0x18` alone, which aborts it into alarm, `ALARM:6`: the HAL leaves a halted homing in alarm too, as P0.14 amended it, so `wait` gives a `Hardware` error until it is homed again. It returns once `!` is sent; the driver's reader sends `0x18` when the report says `Hold:0`, and `wait` gives the reading once it says `Idle`. | The same; feed hold can also come from its stdin. | The halt takes as long as the stage takes to slow down. **Check** that a reset after `Hold:0` leaves the simulator `Idle` at the same `MPos`, with no alarm and no `$X`; and that one while homing alarms, as `ALARM:6`. |
| `home` | `$H`, the only way grbl homes. `$X` would unlock an alarm without homing, and the driver never sends it: until an axis is homed, only its switches limit it (OPTIMA's notes). | `$H`, if the build has homing; its switches are simulated. | grblHAL pushes a report saying `Home` as homing starts, and answers no `?` while it homes, queueing them (P0.06), so the driver reads `Homing` from `$H` until its `ok`. Where homing ends depends on the pull-off, `$27`, and the HAL's `home` is that point: **check** it. |
| `wait` | The driver's own: it waits on its reader's latest report until the stage is still, by its clock, past `timeout` a `Timeout`, and once its `Cancel` is cancelled, `Cancelled`. It knows what it has started: a wait just after `jog` waits for the jog, even before a report says `Jog`. It sends the events up to the reading before it returns, which keeps the trait's promise (ADR-0024). An `ALARM:N` gives a `Hardware` error with grbl's text. | The same. | A report a moment after `Idle` could still carry a hold's last step: **check** that `MPos` doesn't change once a report says `Idle`. |
| `backlash`, `set_backlash` | The driver's own: it keeps the value, and plans each move's path with the HAL's `Backlash::path`. grblHAL can compensate too, if it is built to, on every reversal; a community reference gives its settings as `$160`–`$162`, which grblHAL's wiki doesn't list. The driver keeps it at zero, so the two never add up. | Whether the build has those settings shows in `$$`, and in `$ES`, the list of every setting it has: **check**. | grblHAL's own compensation is history-based: it adds steps when an axis turns back. The HAL approaches every target from one side instead (ADR-0024). |
| `subscribe` | Events from the driver's reader: a state change in a report; `ALARM:N` and `error:N` as error events; `Disconnected` and `Reconnected`, below. | The same. | grblHAL's `[MSG:…]` lines aren't events; the driver logs them. |
| `Disconnected`, `Reconnected` | Events, each with `at`: the serial port closes, or the TCP connection does, or `?` goes unanswered past a deadline. Until it is back, every call that needs it is `Hardware`; `capabilities` and `backlash` still answer. When it comes back, the driver doesn't count on a welcome, which grblHAL's wiki says some boards don't send at connecting: it waits half a second for traffic, then sends 0x87 for a full report, and `$I+` (P0.06). grblHAL greets with `GrblHAL …` at compatibility level 0, after each reset and at power-up, and starts in alarm, `ALARM:11`, if bit 2 of `$22` asks for homing at start. Either way, the HAL sends `Reconnected`, then a `State` event, `Alarm`. | Kill the simulator's process, or close its socket. | A controller that kept its power while only the USB link dropped comes back `Idle`, its position intact. The HAL reports `Alarm` anyway, and a homing follows: safe, and simple. While it homes, grblHAL answers no `?`, so the driver's deadline waits for `$H`'s `ok` instead; an axis that finds no switch within 1.5 times its travel fails the cycle, `ALARM:9`, which bounds it. |

**The fake's faults, on grblHAL:**
- **A stall into alarm.** Open-loop steppers don't know they stalled, so grblHAL can't report a stall as such. What it does report is a limit switch hit during a move, as a hard-limit alarm (`ALARM:1`), and its drivers' faults where the board has them. On the simulator, a limit switch triggered from its stdin.
- **A disconnection:** as above.
- **A refused setting:** the driver refuses a backlash itself; a `$` setting the controller refuses is `error:N`.

**OPTIMA's settings, as an example** of what `capabilities` would read: travel 101 × 101 × 24.5 mm; 480, 480 and 300 mm/min (8,000, 8,000 and 5,000 µm/s); 100, 100 and 50 mm/s²; 6,400 steps a mm, a resolution of 0.156 µm; homing on, every axis towards negative; soft limits, hard limits, and jogs kept within the travel.

## Illumination

**Manual for now:** `ManualIllumination`. The instrument's light is set by hand (Tetera's `docs/hardware.md`: the lights aren't chosen yet), and the user says how it is set. It refuses flashes, as it can't time one.

| Method | If a light were on grblHAL | On grblHAL's simulator | The instrument now | Gap |
|---|---|---|---|---|
| `capabilities` | The driver's configuration: which output is which channel. A setting is checked by `IlluminationCapabilities::check`, which names each problem. | Its outputs are simulated pins. Nothing lights. | The lamp's channel, from the configuration; no flash. | None. |
| `state` | The driver's record: grblHAL doesn't report its outputs' values. | As there. | What the user said. | None. |
| `set`, `on`, `off`, `set_level` | On and off: `M64 P<n>` and `M65 P<n>`, the digital outputs, at once. The level: `M68 E<n> Q<%>`, the analog output, at once. The spindle's PWM (`M3 S…`, `M5`) would also serve. The wiki lists these codes "if driver or plugins supports them". | Parsed, if the build has them. | Recorded. | No colour temperature. Several channels at once need several outputs. |
| `flash` | `M64`, then `M65` after the flash's time, timed by the driver: the serial link's jitter is in it. The motion-synchronised forms (`M62`, `M63`, `M67`) change outputs with the moves, not with the camera's exposure. | As there. | Refused. | A flash timed by the camera's exposure isn't modelled. It needs the camera's trigger output, which P0.08's camera doesn't have, and OPTIMA's own optics board, which steps its LEDs from the exposure signal. |
| `wait` | Until the driver's flash timer ends, or the cancel; then every channel's state. | As there. | At once. | None. |
| `subscribe` | The driver's own events. | As there. | The user's settings. | None. |

**Tetera3's own simulator** (M1's virtual light) sets its channels for real: the simulated camera renders the field under them, and a flash lasts its time on the simulator's clock.

## The objective turret

**Manual for now:** `ManualTurret`, with Mitutoyo's four M Plan Apo objectives (5×, 10×, 20× and 50×, from Tetera's `configs/objectives.toml`), swapped by hand on one mount. The user says which is in place. Each one's pixel size is the nominal one, 2.4 µm over its magnification, for the MIChrome 20's 2.4 µm pixels (Tetera's `docs/hardware.md`) behind a 200 mm tube lens; M3's calibration measures it.

| Method | If a turret were on grblHAL | On grblHAL's simulator | The instrument now | Gap |
|---|---|---|---|---|
| `capabilities` | The driver's configuration: each position's objective, and where its axis puts it. | — | The four objectives; `motorised` false. | None. |
| `reading` | The position from `MPos` on its axis, matched to a position within the resolution. | An A axis, if the build has four. | The objective the user named, or none to begin with. | None. |
| `select` | OPTIMA's changer is grblHAL's A axis: lower the lift first (OPTIMA's notes: "lower the stage before any objective change"), then `G53 G0 A<position>`. grblHAL's tool change (`M6`, with `$341`'s modes) doesn't fit: it is for spindles' tools. | `G53 G0 A…`. | The user's word, at once. | **Two HAL devices on one controller:** the turret's axis and the stage share one grblHAL connection, and the turret must move the stage's Z out of the way first. The HAL's traits don't share a connection or interlock; M2's grblHAL driver does, behind both traits. |
| `wait` | Until the A axis is `Idle`, or the cancel. | The same. | At once. | None. |
| `subscribe` | From the driver's reader. | The same. | The user's word. | None. |

## For P0.14

**Checked against the documentation** that P0.06 read, by P0.14 on 2026-12-22, without its session:

- **The HAL changed in one place.** A homing halted is left in alarm. The trait promised idle after any halt, but grblHAL's reset while homing alarms, `ALARM:6`, and a homing that didn't finish can't vouch for where the stage is. `halt` and `home` say so now, the fake does it, and the suite checks it ([ADR-0024](../adr/0024-the-stage-illumination-and-objective-in-the-hal.md), amended).
- **The rest held,** and the table above gained what the driver must do: read the answers after an error as one refusal, and clear it with an empty line; read `Run:1` and `Run:2` as moving; not count on a welcome, nor on `?` being answered while it homes; and expect `ALARM:11` only where `$22` asks for homing at start. None of these touches the HAL's traits.

**Waiting for P0.06's session,** on grblHAL's simulator: what the documentation doesn't settle. Its findings come after the contracts' freeze at `1.0.0-alpha.1`, and any change they call for to a contract is a phase of its own, under plan §7.5. From the session, check:
- the sign of the travel, from `$23` and `$22`, and where homing ends, with `$27`;
- a long `$J=` jog stopped promptly by `0x85`;
- `!`, then `0x18` once the report says `Hold:0`: `Idle`, at the same `MPos`, without an alarm;
- whether the build has backlash settings in `$$`, and that they are zero;
- the states the reports show during a jog, a move, homing and a hold, against the table above;
- what reconnecting after a killed process shows: the greeting, and the state;
- that `MPos` holds still once a report says `Idle` after a hold, as the trait's promise needs;
- that `0x18` while homing alarms, as `ALARM:6`, as the amended `halt` expects.

Gaps left for later phases:
- **one controller behind two traits,** the stage's and the turret's, with Z lowered before a turn (M2's grblHAL driver);
- **a flash timed by the camera's exposure** (a later amendment to both halves of the HAL);
- **the light's outputs on grblHAL,** if a light is ever wired to it: no colour temperature.
