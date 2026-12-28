# ADR-0026: The grblHAL driver: its links, its protocol and its stand-ins

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.06
- **Amended:** 2026-12-27, by P2.07, after P0.06's session on grblHAL's simulator. The fake follows the session where guesses 5, 6 and 7 were wrong, and where soft limits wait for homing; the guesses the simulator couldn't show stay ([What the session settled](#what-the-session-settled)).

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
- **`Player`:** one link of a session, played back as a `Port`, for P2.20 and the tests. Each write must be the session's next send. What the session received after it is given back at once, or as long after as it came then, on the player's clock. A send that comes early gives back the answers before it at once. A write that isn't the next send fails, naming the entry it expected, and so the link is lost.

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

## Consequences

- **P2.07 builds the HAL's `Stage` on `Controller`:** moves, jogs, homing, halts, alarms and reconnecting, and runs the HAL's stage suite on the fake on a `ManualClock`.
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
- **The simulator for the tests:** it isn't built, and a fake on a `ManualClock` reaches every path, the faults among them, to the step.
