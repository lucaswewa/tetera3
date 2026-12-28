# ADR-0026: The grblHAL driver: its links, its protocol and its stand-ins

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.06
- **Amended:** 2026-12-27, by P2.07, after P0.06's session on grblHAL's simulator. The fake follows the session where guesses 5, 6 and 7 were wrong, and where soft limits wait for homing; the guesses the simulator couldn't show stay ([What the session settled](#what-the-session-settled)). And P2.07's HAL stage on the controller, and its provider ([The stage](#the-stage-grblstage)); the recorder leaving grblHAL's words out, and the player's lenient play, for the suite played back on sessions recorded on the simulator ([The recorder and its player](#the-recorder-and-its-player)).
- **Amended:** 2026-12-28, by P2.28, as ADR-0024 now has it, on the owner's word: on a stage that doesn't home, `home` unlocks it where it stands, resetting the controller first where its alarm needs a reset, sending `$X` where the controller is in alarm, and reading the position again. It changes "Alarms are held until it is homed" and "It never sends `$X`: unlocked, the stage would vouch for a position it can't" ([The stage](#the-stage-grblstage)); the consequence "A stage that doesn't home stays in alarm once it is in one, until it is opened again" ([Consequences](#consequences)); and the alternative "`$X` out of an alarm" ([Alternatives considered](#alternatives-considered)). And the sessions played back gain the unlock's, recorded on the simulator.

## Context

M2 drives the stage through a grblHAL controller. P2.06 talks to one, over USB serial or TCP; P2.07 builds the HAL's `Stage` on that; P2.20 runs it on the real stage. grblHAL's simulator isn't built yet: P0.06 merged without its session, and [docs/hardware/grblhal.md](../hardware/grblhal.md) holds what grbl 1.1's and grblHAL's documentation say, marked *Waiting*. So P2.06 works from that documentation, from P0.06's spike, and from stand-ins.

What the documentation says that shapes the driver:

- **Each line gets one answer,** `ok` or `error:N`, in order. Everything else is pushed: the welcome, `ALARM:N`, status reports, and bracketed lines such as `[MSG:…]`. A sender may stream lines while they fit in the controller's receive buffer, counting their bytes.
- **The real-time bytes** act at once, outside the buffer: `?` a report, `~` resume, `!` hold, 0x18 reset, 0x85 cancel a jog, and grblHAL's 0x87 a full report. A line can't carry `?`, `!` or `~`: the controller takes them out.
- **There is no welcome to count on** at connecting, as some boards aren't reset then. grblHAL advises waiting half a second, sending 0x87, then `$I+`.
- **At compatibility level 0,** grblHAL's default, an error is given again to the lines after it, until an empty line or a `$` command clears it.
- **No `?` is answered while it homes.** In a limit's alarm, or the e-stop's, only reports are answered until a reset.

P0.06's spike read the lines (`parse`), recorded the session (`record`), and talked over TCP (`link`) to a fake over pipes. `tetera-grbl` is in layer 2, with no unsafe code, its time from a `Clock`, and its tests on a `ManualClock`, with no COM port opened.

## Decision

### The links

- **A `Port`** is what a link reads and writes: a read blocks until bytes come and gives 0 once the port is closed at either end; a write writes all its bytes; `close` makes a read waiting return. Four implement it: a serial port, TCP, the fake's connection, and a session played back.
- **`SerialPort`,** through `serial2`, by its name (`COM3`): raw, 8 data bits, no parity, one stop bit, no flow control, 115,200 baud unless told, and DTR set, where the port has the line, as terminals set it. A missing port is `NotFound` and names the ports there are; one open in another program is `Busy`.
- **`TcpPort`:** connected within a time, without Nagle's delay.
- **Both read in turns of 100 ms,** looking between them whether they were closed, and write within 5 s.
- **`Link`** reads on a thread of its own, records each line with when its end came, and hands it on.
  - **Lines** end at a line feed, a carriage return before it dropped, or at 4,096 bytes.
  - **Lost:** once a read finds the port closed or failed, a write fails, or the controller closes it, saying why, the link is lost, once, with that reason. It closes the port at its own end too, as a TCP connection the far end shut is otherwise held half open, then hands on `Lost`.
  - **The far end gone,** whether a read or a write finds it (end of file, a reset, a broken pipe, an aborted connection), reads as "closed by the other end".

### The protocol: `Controller`

- **One line, one answer, in order.** `send` gives a `Ticket`, `answer` waits for its `Answer`: the reply, the lines that came with it (`$G`'s, `$$`'s), and when it was sent and answered. `command` is both.
- **Lines go within the receive buffer:** the build's, from `$I`'s `[OPT:…]`, less one, and grbl's 128 less one until the build is read. A line waits for room; one longer than the buffer is refused.
- **An error's repeats are told apart.** Each empty line and each `$` line starts a new epoch. An error in the epoch it came in answers the lines after it as `Reply::Repeated`: they weren't tried. Before the next line of a caller's after an error, the controller sends an empty line of its own, whose answer it takes, so that line is tried.
- **A reset** sends 0x18 and waits for the welcome. The lines waiting for an answer fail as `Cancelled`. A reset that brings no welcome within its time loses the link. A welcome no reset asked for is a restart: they fail as `Hardware`.
- **The greeting:**
  1. it listens until `hello` (500 ms) has passed since the start, keeping what it heard;
  2. it asks with 0x87, which grblHAL answers within `hello` with a full report that names the firmware (`FW:`), and else with `?`;
  3. it reads the build with `$I+`, or `$I` where that is refused, and takes the axes and the buffer from it;
  4. it reads the settings, `$$`.

  A controller in a limit's alarm answers only reports, and the greeting says it is in that alarm.
- **Reports** are kept, the latest with its time, and the last work offset with them, so the machine's position reads from `MPos`, or from `WPos` and `WCO`. The alarm comes from `ALARM:N`, and from a full report's `Alarm:N`. A full report is kept apart, as a `?` asked at once may answer after it.
- **Events** go to each subscriber: a report, an alarm, a reset with its welcome, a message, a line that couldn't be read with why, and the link's loss.
- **Homing:** a `$H` marks it homing until its answer, an alarm or a reset, and so does a report that says `Home`, until homing ends. An ask while it homes waits for homing to end, and its time runs from then.
- **The pace:** a thread asks for a report every 200 ms while the controller may be moving and every second while it is still, and nothing before `hello`. A controller that answers no `?` for 2 s loses the link, except while it homes or resets. A controller may be run without a pace.

### What it reads

- **A line by its kind:** `ok`, `error:N`, `ALARM:N`, the welcome, a status report, a bracketed line, a setting, or anything else. What can't be read is refused with the field it names: `MPos: 2 values, not 3`.
- **A status report's every field:** its state and substate, `MPos` or `WPos`, `WCO`, `FS` or `F`, `Bf`, `Ln`, `Pn`, `Ov` and `A`; grblHAL's `H`, `WCS` and `MPG`, read; and the rest kept as they came, as grblHAL asks senders to expect fields to grow.
- **`$$`** by number, with each axis's steps a mm, fastest rate, acceleration and travel; **`$I`'s build:** its version, date, options, planner blocks, buffer and axes, with grblHAL's `NEWOPT`, `AXS`, `FIRMWARE` and the rest.
- **Alarms and errors by number,** each the documentation names described in our own words, and the rest pointing to `$EA` and `$EE`.

### The recorder and its player

- **`Recorder`:** every byte sent and line received, with its time to the µs on the clock, a letter for each link, and notes. It keeps them all or the last few, and writes them as they come, to a file or any writer, as plain text in P0.06's format.
  - **grblHAL's own words are left out** (P2.07), as P0.06's recorder leaves them out: on its `[SETTING:…]`, `[ALARMCODE:…]` and `[ERRORCODE:…]` lines, each field with a letter or a byte past ASCII is written `~`, but a setting's unit, and every header says so. The ids, codes, units, formats and limits stay, and every other line, the protocol's own, is kept as it came (`record::clean`, ported from the spike).
- **`Player`:** one link of a session, played back as a `Port`, for P2.20 and the tests. Each write must be the session's next send. What the session received after it is given back at once, or as long after as it came then, on the player's clock. A send that comes early gives back the answers before it at once. A write that isn't the next send fails, naming the entry it expected, and so the link is lost.
  - **A lenient play** (P2.07), for a controller that asks for reports at its own pace, as the stage's does: the session's `?`s are passed over, and each other send must be the next. What the session received comes back at once and in order, but each report comes only for a `?` or 0x87 written, as grblHAL answers each with one. Reports before a send that nobody asked for are passed over, and a `?` with none left before the next send gets the last report again. It can't tell a report pushed from one asked for, and it doesn't check when a send came among the reports.

### The fake

`FakeController` is a controller after grblHAL's documentation, on any clock, over a `Port` of its own: grblHAL's by default (35 planner blocks, 1,024 bytes, `$I+`, 0x87, errors repeated), or grbl 1.1's (`FakeOptions::grbl()`: 15 blocks, 128 bytes, none of those).

- **It moves:** a planner of blocks, each a straight line at its feed or the axes' fastest; jogs, cancelled by 0x85; holds through `Hold:1` to `Hold:0` and a resume; soft limits; homing that takes its time; alarms, resets and their welcomes; `$G`, `$X` and settings written.
- **Its faults, on demand:** the connection closed, reads or writes failing, silence, lines pushed, an alarm raised, a restart, homing failing or never ending, a buffer said to be bigger than it is. It counts what overflowed its buffer.
- **Its guesses,** where the documentation says nothing, until P0.06's session on the simulator settles them:
  1. homing leaves `MPos` at a home the test names, 0 by default;
  2. each axis's travel, `$130` and on, runs from 0 towards minus, or towards plus where its bit in `$23` is set, for the soft limits;
  3. a homing that fails alarms, `ALARM:N`, then restarts with its welcome, and `$H` gets no answer;
  4. a line whose target is past the soft limits alarms, `ALARM:2` and `[MSG:Reset to continue]`, and gets no answer before a reset;
  5. a reset in `Hold:1` alarms as one while moving, `ALARM:3`;
  6. the `?`s asked while it homes get one report once it ends;
  7. a block moves at its speed from start to end, slowing at the acceleration only for a hold or a jog's cancel;
  8. grbl 1.1 refuses `$I+` with `error:3`.

### What the session settled

P0.06's session on grblHAL's simulator ([docs/hardware/grblhal.md](../hardware/grblhal.md#adr-0026s-guesses)) found three of the guesses wrong, and the fake follows it:

- **5. A reset in a hold** leaves it `Idle`, with no alarm, where the axis had slowed to, in `Hold:1` as in `Hold:0`. The fake, as grblHAL, alarms at no reset in a hold. As grbl 1.1, it still alarms at one in `Hold:1`, as grbl 1.1's wiki says: a guess, which no session has checked.
- **6. While it homes,** no `?` is answered and none is queued, unless `$10`'s bit 12 asks for reports while homing. A report saying `Home` is pushed as homing starts from `Idle`, and none as it starts from `Alarm`.
- **7. Each block speeds up from rest and slows to rest** at the acceleration of its slowest axis, reaching its feed only if the block is long enough: the simulator's 1 mm at 250 mm/min, at 10 mm/s², never passed about 180 mm/min and took 0.63 s. The fake joins no blocks, as the simulator moved each alone.

It found guess 3 right: a homing that fails alarms, then restarts with its welcome, and `$H` gets no answer. And something no guess named: **soft limits don't act until it has homed,** and the fake's don't either.

The simulator couldn't show the rest. It simulates no limit switches, so every homing fails (`ALARM:9`), and nothing it does is past the soft limits, which leaves guesses 1, 2 and 4; and it is grblHAL, which takes `$I+`, which leaves guess 8. They stay as guessed until a real stage, or grbl 1.1, shows them.

### The stage: `GrblStage`

P2.07 builds the HAL's `Stage` on a `Controller`, from the walk-through ([docs/hal-walkthrough/stage.md](../hal-walkthrough/stage.md)) and P0.06's session.

- **Its capabilities are the controller's settings,** read from `$$` and `$I` as it connects:
  - each axis's travel runs from 0 towards minus, by `$130` and on, or towards plus where its bit in `$23` is set (guess 2);
  - its fastest speed is `$110` and on, and its acceleration `$120` and on;
  - its resolution is the coarsest axis's step, by `$100` and on, and at least the µm a report gives;
  - it homes, to 0, if `$22`'s bit 0 says so (guess 1), and else refuses `home`;
  - its model is `$I`'s firmware, version, date and driver.

  A controller with fewer than three axes is refused. Settings changed while the link was lost are said with an error event; the stage keeps the ones it read first until it is opened again.
- **Its lines carry their own modes:** a move is `G21 G90 G53 G1 X… Y… Z… F…`, in mm and mm/min, or `G0` with no speed asked, through a point past the target first where the backlash asks for one. A jog is `$J=G53 G21 G90 … F…`, to where the velocity meets the end of the travel, each axis kept to its fastest. A modal state left by another sender changes nothing.
- **A motion's `ok` means it is queued,** not done. It is over at the first report after its `ok`s that says `Idle` with the planner empty, by `Bf`: as many blocks free as `$I` says, or the most a report has shown. Without `Bf`, it is over once a report has shown it moving or away from where it started, or at the fifth `Idle`, as P0.06's probe waited. `MPos` is still once a report says `Idle`.
- **A halt, by the controller's real-time bytes:**
  - a jog is stopped with one 0x85, which P0.06 found cancels a jog even sent with its line;
  - a move is held with `!`, then reset with 0x18 once a report says `Hold:0`, or `Idle` with blocks queued, which empties the planner and keeps the position with no alarm, as P0.06 found. The first report after the welcome gives where it stopped. A report that says it still runs gets `!` again, as one sent before its line came is lost. The hold counts from the report after the answer to a `?` the `!` overtook, as grblHAL may have made that answer before the hold: a report made before it says nothing of it (P2.07, found by the suite played back);
  - homing is reset with 0x18 alone. That alarms, `ALARM:6`, and leaves the stage in alarm with no error event: a halt asked for is no fault.

  A halt that hasn't ended within twice the longest an axis takes to slow from its fastest, and 10 s, closes the link.
- **Homing** is `$H`, from `Idle` or alarm. As no `?` is answered while it homes, it ends by `$H`'s `ok`, the first report after which gives where it is; or by an alarm, after which it stays homing until the controller's restart, `$H`'s answer or a deadline, as P0.06 saw the simulator restart itself after `ALARM:9`; or by a welcome. One that hasn't ended within twice its search, 1.5 times each axis's travel at `$25` or its fastest, and 10 s, closes the link. In a limit's alarm or the emergency stop's, which answer only reports until a reset, it resets the controller first.
- **Alarms are held until it is homed,** or, on a stage that doesn't home, unlocked: `ALARM:N`, a report's `Alarm`, `Door`, `Sleep`, `Check` or `Tool`, and a restart that no reset asked for, each with an error event naming it. A stage that homes never sends `$X`: unlocked, it would vouch for a position it can't.
- **A stage that doesn't home is unlocked by `home`,** bit 0 of `$22` off (P2.28). In alarm, `home` takes it out where it stands, before it returns. In an alarm that answers only reports until a reset, a limit's or the emergency stop's, it resets the controller first, as homing does, the reset's welcome counted as asked for; where a report then says the controller is in alarm, it sends `$X`; and it is idle at the position the controller's latest report gives, read under the stage's lock, as the supervisor reads it. An alarm of the stage's own, a restart's or a reconnection's, leaves the controller idle, so it sends neither. A controller that isn't idle by then, or a link lost meanwhile, leaves the stage in alarm, as `Hardware`. In alarm, a motion's and a wait's errors say to unlock it, where a stage that homes says to home it. Out of alarm, whatever it is doing, it refuses `home`, as `InvalidArgument`, sending nothing.
- **The link lost,** by a read or a write, the far end, 2 s of silence or a deadline, is said with `Disconnected`, at the loss's time. Then it connects again: at once, then after half a second, doubling to 10 s, each try greeted afresh, until it is back or dropped. Back, it says `Reconnected`, then that it is in alarm at the position read again, as it can't vouch for where it is. While it is gone, every call that needs the controller is `Hardware`.
- **The HAL's backlash is the stage's own,** taken by approaching from one side. It is refused on an axis where grblHAL compensates itself, by `$160` and on, so that the two never add up. It writes none of the controller's settings: they are the stage's builder's.
- **A thread of its own,** the supervisor, watches the controller: it reads each report, ends each motion, holds each alarm and connects again. Each wait is on the clock, so the tests drive it on a `ManualClock`.
- **The provider `grbl`:** a serial port by its name and baud rate, or, with no port named, TCP to a host and port, `127.0.0.1:23` unless set. It opens the stage on the instrument's clock, its session kept in memory, the last 20,000 entries.
- **Tested on both stand-ins.** The HAL's stage suite runs on the fake, on a `ManualClock`, and on grblHAL's simulator with `TETERA_GRBL_SIM=1`, on the system's clock, as do the walk-through's eight checks and the server's jog. Each simulator runs on a port the system picks, in a fresh folder of its own, one at a time. Its launcher takes its welcome as its first client, as only the first gets one, and lets go, so the stage connects as the next. It is stopped by its process ID, and its port confirms it has ended.

  And the suite is played back without the simulator, on sessions recorded on it with `TETERA_GRBL_RECORD=1`, one for each of the suite's checks, and one for the check a stage that doesn't home runs out of alarm (P2.28), kept with the crate's tests (`tests/fixtures/simulator/`) and cleaned of grblHAL's words. Each line and real-time byte the stage writes must be what it sent on the simulator, its `?`s aside, so the gates check the driver against grblHAL's own text (`tests/recorded.rs`).

## Consequences

- **P2.07 builds the HAL's `Stage` on `Controller`:** moves, jogs, homing, halts, alarms and reconnecting, and runs the HAL's stage suite on the fake on a `ManualClock`, and on the simulator.
- **A stage that doesn't home leaves alarm where it stands,** through the HAL's `home`, its one way out of alarm, and then moves from a position it can't vouch for (P2.28). The simulator as built is one, and with homing on, its homing always fails.
- **A move's end waits for a report:** up to 200 ms, the pace's, after the controller has stopped.
- **The supervisor is a thread for each stage,** and the link's reader and the pace's two more.
- **P2.20 records a session on the real stage,** and the player plays it back.
- **The fake's guesses may be wrong.** A test parses every line of P0.06's session once it is recorded, and the fake follows where the session differs.
- **Streaming trusts the buffer `$I` says.** One said bigger than it is overflows, and the controller can't see it; the fake counts what it lost, and a test does it on purpose.
- **Closing a link takes up to 100 ms** on a serial port or TCP, the reader's turn.
- **An error costs an exchange:** the empty line before the next line.
- **The pace's `?`s are traffic:** five a second while moving, one while still. They are also how a controller gone quiet is found.
- **A line cut short by the loss** is handed on as it came, before the loss.

## Alternatives considered

- **One line at a time,** each waiting for its answer: simpler, but a planner of short moves would starve between them.
- **Counting on the welcome at connecting:** grblHAL advises against it, as some boards aren't reset as the port opens.
- **Taking each `error:N` as the line's own:** a caller would retry lines that were never tried, and the lines after an error would never run until something cleared it.
- **Asking for reports only when a caller wants one:** a controller gone quiet while idle would go unseen.
- **The `serialport` crate:** M2's kickoff chose `serial2`, which added no crate to the lock but itself.
- **A session as JSON:** P0.06's plain text reads as it is, diffs in git, and needs no serde.
- **The simulator alone for the tests:** a fake on a `ManualClock` reaches every path, the faults among them, to the step, and the simulator can't: it simulates no switches, and keeps its time only roughly. Built since P2.06, it checks what the fake models (P2.07).
- **`$X` out of an alarm on a stage that homes:** it clears the alarm without homing, so the stage would claim a position it can't vouch for. A stage that doesn't home has no other way out, and the owner chose it for that (P2.28).
- **A reset alone to halt a move:** one while moving alarms only sometimes, P0.06 found, and stops the axes at once, so the position may be lost. The hold slows it to a stop first, and the reset then keeps the position.
- **A motion over at its `ok`:** grblHAL answers a motion once it is queued.
- **Writing `$160` and on to 0** to make way for the HAL's backlash: the controller's settings are its builder's, and a driver that writes them changes the machine for every sender.
