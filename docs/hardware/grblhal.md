# grblHAL, on its simulator

**Status: Waiting.** grblHAL's simulator isn't unpacked yet, so this page holds what grblHAL's and grbl 1.1's documentation say, for P2.06's protocol and fake. The probe (`spikes/grbl-probe/`, P0.06) is written and tested against these formats. Its session on the simulator, and the differences it finds, come on a later branch once the owner has built the simulator. P0.14 went ahead without them, saying so, and P0.06 merged on 2026-12-25 as its fallback leaves it (`docs/phases/m0.md`).

Sources, read 2026-12-21:

- **grbl 1.1's wiki**, which grblHAL follows unless it says otherwise: [Interface](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Interface), [Commands](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Commands), [Jogging](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Jogging);
- **grblHAL's core wiki:** [Report extensions](https://github.com/grblHAL/core/wiki/Report-extensions), [Compatibility level](https://github.com/grblHAL/core/wiki/Compatibility-level), [Additional or extended settings](https://github.com/grblHAL/core/wiki/Additional-or-extended-settings), [For sender developers](https://github.com/grblHAL/core/wiki/For-sender-developers), [Changes from grbl 1.1](https://github.com/grblHAL/core/wiki/Changes-from-grbl-1.1);
- **grblHAL's simulator:** its [README](https://github.com/grblHAL/Simulator).

Each is described here in our own words. The simulator's and grblHAL's source code wasn't opened.

**Licences.** grblHAL's core and its simulator are both GPL-3.0-or-later, by the `COPYING` file in each repository. Tetera3 runs the simulator as a program of its own, over TCP, and copies none of its code, as it does with the OpenFlexure Microscope's.

## The build

*Waiting for the owner:* the zip's name, the `.exe` files' names and sizes, the Web Builder's settings, and `$I`'s version and options.

## Running the simulator

The README documents little:

- **Two programs.** `grblHAL_sim` is the simulator. `grblHAL_validator <file>` checks that grblHAL parses a G-code file.
- **`-p <port>`** makes the simulator a raw telnet server on that port, instead of talking on its stdin and stdout. Its stdin is then free for hardware events: a feed hold, a cycle start, a limit switch set or cleared. The keys aren't documented.
- **`-n`, `-s <file>`, `-b <file>`** appear in its example without a word on what they do: the file names suggest the step pulses and the planned blocks.
- **`-d <folder>`** mounts a folder as its SD card. It is new, and lightly tested on Linux.
- **Its time:** it runs in approximate real time, with its peripherals on a thread of their own. There is no documented option to run faster.
- **Its caveats:** it calls itself experimental, a proof of concept under heavy development, so things may not work, or may act unexpectedly (plan R14).
- **Undocumented:** how many clients it takes on TCP, whether it greets on connecting, which address it listens on, where it keeps its settings, and whether it simulates limit switches for homing. The session finds out.

## How grblHAL talks

**Lines and answers.** Each line sent ends with a newline, and gets exactly one answer: `ok` if it was taken, or `error:N` if not. Everything else that comes is pushed: the welcome, `ALARM:N`, status reports, and bracketed lines such as `[MSG:…]`. A motion's `ok` means it was queued, not that it has finished.

**Real-time bytes** skip the queue and act at once, with no answer of their own:

| Byte | What it does |
|---|---|
| `?` (grblHAL also 0x80) | Asks for a status report |
| `~` (0x81) | Cycle start: resumes a feed hold |
| `!` (0x82) | Feed hold: slows to a stop, `Hold:1` then `Hold:0`. In a jog it cancels the jog instead |
| 0x18 | Soft reset |
| 0x85 | Jog cancel: holds the jog, flushes the jogs queued after it, and returns to `Idle`. Ignored unless in `Jog`, or while a cancel is under way |
| 0x87 | grblHAL's: a full report, with the fields otherwise sent only when they change |
| 0x19 | grblHAL's: a stop, like a reset but without the warm restart |
| 0x83 | grblHAL's: the parser state, as `$G` gives it |

Bytes from 0x80 up go as raw bytes, not encoded. grblHAL's `$39` turns the printable ones, `?`, `!` and `~`, off.

**The welcome** comes at power-up and after every reset. grbl 1.1's is `Grbl 1.1h ['$' for help]`. grblHAL's starts with `GrblHAL` at compatibility level 0, its default, and with `Grbl` at level 1 and up. Then may come `[MSG:'$H'|'$X' to unlock]`, if it starts in alarm. grblHAL tells senders not to count on a welcome at connecting, as some boards aren't reset then: it suggests waiting half a second for traffic, sending 0x87, then `$I+`.

**An error repeats.** At level 0, grblHAL answers the lines after an error with the same error, until a reset, a `$` command or an empty line clears it.

## `$I`: the build

`[VER:<version>.<date>:<name>]`, such as `[VER:1.1f.20261215:]`, and `[OPT:<letters>,<planner blocks>,<receive buffer bytes>]`, to which grblHAL adds the number of axes and of tools, then `ok`. grbl 1.1's letters for options built in: `V` variable spindle, `N` line numbers, `M` mist, `C` CoreXY, `P` parking, `Z` homing sets the origin, `H` single-axis homing, `T` two switches on one input, `A` feed overrides while probing, `2` dual motors, `L` alarm at power-up; and for safety options left out: `*`, `$`, `#`, `I`, `E`, `W`.

`$I+` adds grblHAL's lines: `[AXS:<n>:<letters>]`, `[NEWOPT:…]` (such as `HOME` homing, `ENUMS` the code lists, `RT+` the real-time bytes from 0x80, `SED` setting descriptions), `[FIRMWARE:grblHAL]`, `[SIGNALS:…]`, `[AUX IO:…]`, `[DRIVER:…]`, `[DRIVER VERSION:…]`, `[DRIVER OPTIONS:…]`, `[BOARD:…]`, and a `[PLUGIN:…]` for each plugin.

## `$$`: the settings

`$N=value`, one a line, then `ok`. The ones the HAL reads ([the walk-through](../hal-walkthrough/stage.md)):

| Setting | What |
|---|---|
| `$100`–`$102` | Steps a mm, X, Y and Z |
| `$110`–`$112` | Fastest rate, mm/min |
| `$120`–`$122` | Acceleration, mm/s² |
| `$130`–`$132` | Travel, mm |
| `$10` | What reports carry, by bit: 0 `MPos` rather than `WPos`, 1 `Bf`, 2 `Ln`, 3 `FS`, 4 `Pn`, 5 `WCO`, 6 `Ov`, 7 probe coordinates, 8 a sync on a change of offset, 9 the parser state on a change, 10 the alarm's substate, 11 the run's |
| `$20`, `$21` | Soft limits; hard limits, with grblHAL's strict mode in bit 1 |
| `$22` | Homing, by bit in grblHAL: 0 on, 1 single-axis commands, 2 homing needed at start, 3 the machine's origin at the homed position, 4 two switches on one input, 5 axes homed by hand, 6 a reset may clear the start's alarm, 7 keep the homed state across a reset |
| `$23` | Which axes home towards negative, by bit |
| `$24`, `$25`, `$26`, `$27` | Homing's locate and seek feeds, its debounce, and its pull-off |
| `$40` | grblHAL's: jogs kept within the travel of homed axes |
| `$43`, `$44`–`$49` | grblHAL's: homing's locate cycles, and which axes home in each pass |

grblHAL lists every setting it has with `$ES`, the alarms with `$EA` and the errors with `$EE`. Backlash compensation isn't on the wiki's pages. Whether this build has it shows in `$ES`, and in `$$` if it has the `$160`–`$162` a community reference gives (the walk-through).

## Status reports

`<State|MPos:x,y,z|…>`: the state first, then the position, `MPos` or `WPos` as `$10` says, and other fields after, in any order, `|` between fields and `,` between values. Some fields come only when they change, or every so many reports (`WCO`, `Ov`), and some only when they aren't empty (`Pn`, `A`). grblHAL asks a sender to ignore fields it doesn't know, and to expect lists to grow.

**The states:** `Idle`, `Run`, `Hold`, `Jog`, `Alarm`, `Door`, `Check`, `Home`, `Sleep`, and grblHAL's `Tool`. Their substates: `Hold:1` slowing, where a reset alarms; `Hold:0` stopped, ready to resume; `Door:0` to `Door:3`; grblHAL's `Run:1`, a hold waiting, and `Run:2`, probing; and `Alarm:N` in a 0x87 report with `$10`'s bit 10.

**The fields:** `MPos`/`WPos` the position; `WCO` the work offset, `WPos` = `MPos` − `WCO`; `FS` the feed and spindle speed, or `F` the feed; `Bf` the planner's free blocks and the receive buffer's free bytes; `Ln` the line number; `Pn` the inputs that are on (`X`, `Y`, `Z` limits, `P` probe, `D` door, `H` hold, `R` reset, `S` cycle start, and grblHAL's others); `Ov` the overrides; `A` the accessories. grblHAL adds `WCS`, `MPG`, `H` (homed, with an axis mask), `D`, `Sc`, `TLR`, `FW`, `In` and `SD`.

**Asking for them.** grbl 1.1 advises 5 reports a second at most on a serial port, 10 perhaps; each comes within 5 to 20 ms. grbl ignores `?` while it homes. grblHAL, at level 0, pushes a report saying `Home` as homing starts, and gives no answer to `?` while it homes: its wiki says the requests are queued.

## Moves, jogs, holds and alarms

- **Jogs:** `$J=` and G-code words: axis words and `F`, with `G20`/`G21`, `G90`/`G91` and `G53` for that line alone; anything else is `error:16`. Taken only in `Idle` or `Jog`. A target past the soft limits is `error:15`, with no alarm. Jogs queue. grbl's wiki jogs continuously by streaming short jogs and sending 0x85 on release; after a cancel, `G4P0`'s `ok` comes once it is done.
- **A soft reset:** while still, the position is kept and no alarm follows; while moving, `ALARM:3`, as the position can't be vouched for; in `Hold:1`, an alarm, which the wiki doesn't number; while homing, `ALARM:6`.
- **Alarms:** `ALARM:1` a hard limit; `2` a target past the soft limits, the position kept; `3` a reset in motion; `4` and `5` probing; `6` to `9` homing failed: a reset, the door, the pull-off not clearing the switch, the switch not found. grblHAL's `10` is the e-stop, and `11` homing needed at start. A limit's alarm needs a reset first, after `[MSG:Reset to continue]`.
- **Homing** ([grbl 1.1's homing page](https://github.com/gnea/grbl/wiki/Set-up-the-Homing-Cycle), [its configuration page](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Configuration)): `$22=1`, and switches at fixed places on the limit inputs. By default Z homes first, then X and Y together, each towards positive unless its bit in `$23` is set. Each axis seeks fast at `$25` until its switch trips, backs off by `$27`, locates slowly at `$24`, and backs off by `$27` again. An axis that finds no switch within 1.5 times its travel fails the cycle (`ALARM:9`), and a pull-off that doesn't clear the switch fails it too (`ALARM:8`). **Neither page says** what `MPos` homing leaves, which way the travel runs from there, or whether the switch or the pulled-off point is the origin: the session shows it.
- **Soft limits:** `$20` needs homing on. `$130`–`$132` are each axis's travel from end to end, used only for soft limits. A G-code target past them holds the feed and alarms (`ALARM:2`), keeping the position; a jog past them is refused (`error:15`).
- **Unlocking:** `$X` gives `[MSG:Caution: Unlocked]`, then `ok`. `$H` homes, and only if `$22` turns it on; otherwise `error:5`. grbl 1.1 starts in alarm when homing is on (its `L` option); grblHAL when `$22`'s bit 2 asks for homing at start, as `ALARM:11`.

## The session

*Waiting for the simulator.* The probe records, for P0.14's list in [the walk-through](../hal-walkthrough/stage.md#for-p014): the sign of the travel and where homing ends; a long jog stopped by 0x85; `!`, then 0x18 at `Hold:0`; backlash settings in `$$` and `$ES`; the states during a jog, a move, homing and a hold; reconnecting after the process is killed; whether `MPos` holds still once a report says `Idle`; and that 0x18 while homing alarms, as `ALARM:6`, with what a move then needs. [P0.06's notes](../notes/P0.06.md#for-p014) give each check, what the documentation says of it, and the `found:` line that will answer it.

It also answers plan §7.4's two questions for the stand-ins: whether two simulators run at once, on different ports, and whether a second client can connect to one.

## What the simulator can't show

For P2.06, P2.07 and P2.20, which test these against a fake, or on the stage:

- **A serial port's timing:** its baud rate, the receive buffer filling, and characters lost. TCP on loopback delivers at once and in order.
- **The controller's USB serial dropping out,** and coming back with the controller still powered, its position kept.
- **A real stage's limits and stalls:** switches that bounce, a stall the steppers can't detect, the stage's own backlash.
- **Real time:** the simulator keeps approximate time on a loaded laptop, so its timings are no controller's.
