# grblHAL, on its simulator

**Status: recorded on the simulator,** on 2026-12-27. The orchestrator built grblHAL's simulator for Windows, on the owner's word, and P0.06's probe (`spikes/grbl-probe/`) recorded a session on it, [session.txt](../../spikes/grbl-probe/session.txt), with what it found as `found:` lines. This page gives what grblHAL's and grbl 1.1's documentation say, the build, how it runs on Windows, what the session found, and where the simulator differs from the documentation: for P2.06's protocol and fake, P2.07's stage, and the walk-through's checks. P0.14 went ahead without the session, and P0.06 merged on 2026-12-25 as its fallback left it; this is its second branch, `p/0.06-on-the-simulator`.

Sources:

- **grbl 1.1's wiki**, which grblHAL follows unless it says otherwise: [Interface](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Interface), [Commands](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Commands), [Jogging](https://github.com/gnea/grbl/wiki/Grbl-v1.1-Jogging), read 2026-12-21;
- **grblHAL's core wiki:** [Report extensions](https://github.com/grblHAL/core/wiki/Report-extensions), [Compatibility level](https://github.com/grblHAL/core/wiki/Compatibility-level), [Additional or extended settings](https://github.com/grblHAL/core/wiki/Additional-or-extended-settings), [For sender developers](https://github.com/grblHAL/core/wiki/For-sender-developers), [Changes from grbl 1.1](https://github.com/grblHAL/core/wiki/Changes-from-grbl-1.1), read 2026-12-21, and on 2026-12-27 for what `NEWOPT`'s `TC` and `HOME` and a report's `H` mean;
- **grblHAL's simulator:** its [README](https://github.com/grblHAL/Simulator), read 2026-12-21, and its programs' own `-h` and `-v`, run 2026-12-27.

Each is described here in our own words. The simulator's and grblHAL's source code wasn't opened: the programs were run, and their documentation and output read.

**Licences.** grblHAL's core and its simulator are both GPL-3.0-or-later, by the `COPYING` file in each repository. Tetera3 runs the simulator as a program of its own, over TCP, and copies none of its code, as it does with the OpenFlexure Microscope's.

## The build

The orchestrator built it on 2026-12-27, in the owner's place and on their word ([P0.01's notes](../notes/P0.01.md)), with grblHAL's Web Builder, v1.0.1, at `https://svn.io-engineering.com:8443/?driver=Simulator`, which said it was "Updated to grblHAL build/patch 20261215". The driver is *Simulator* and the board *Windows*, with everything else at its default. The browser pane couldn't save the download, so the orchestrator sent the page's request again with curl: `POST /builder` with the driver `Simulator`, the URL `https://github.com/grblHAL/Simulator`, the board `WIN64`, and four symbols, `PROBE_ENABLE=1`, `ACCELERATION_TICKS_PER_SECOND=100`, `CONTROL_ENABLE=70` and `SPINDLE_ENABLE=0`.

**The zip** came back as `application/x-zip-compressed`, with no file name: 678,762 bytes, SHA-256 `1776890de61db074eb9b73ad760d49d3ac9b7b8070d210b75e79751f24ffd481`. It holds two programs, both 64-bit Windows console programs dated 2026-12-27 04:50, unpacked into `spikes\grbl-probe\sim\` in the main checkout, which git ignores:

| File | Bytes | SHA-256 |
|---|---|---|
| `grblHAL_sim.exe` | 1,079,306 | `6915b21d…74e` |
| `grblHAL_validator.exe` | 964,569 | `5b9b09af…206` |

A later build from the same page may differ, so these hashes name this one. `grblHAL_sim -v` says: build type *None*, compiler GNU 13.0.0, target Windows, built Dec 27 2026 13:50:34, the builder's time.

**`$I`,** and **`$I+`, which gives the same ten lines,** though grblHAL's wiki says `$I+` adds some:

```text
[VER:1.1f.20261215:]
[OPT:VNML+,100,1024,3,0]
[AXS:3:XYZ]
[NEWOPT:ENUMS,RT+,TC,SED]
[FIRMWARE:grblHAL]
[SIGNALS:D]
[NVS STORAGE:*EEPROM]
[DRIVER:Simulator]
[DRIVER VERSION:261212]
ok
```

grbl 1.1's protocol at grblHAL's patch of 2026-12-15, with no name. The options built in: `V` a variable spindle, `N` line numbers, `M` mist, `L` an alarm at power-up while homing is on, and `+`, which none of the pages read names. 100 planner blocks, a receive buffer of 1,024 bytes, 3 axes and no tools. `NEWOPT`'s `TC` is a manual tool change; `HOME`, which grblHAL's wiki says comes with homing, isn't among them, as `$22` was 0 when `$I` was read. `[NVS STORAGE:*EEPROM]` is on none of the pages read.

**`$$`:** 84 settings, as the build left them:

```text
$0=5.0 $1=25 $2=0 $3=0 $4=7 $5=0 $6=0 $9=1 $10=511 $11=0.010 $12=0.002 $13=0 $14=0
$15=0 $17=0 $18=0 $19=0 $20=0 $21=0 $22=0 $23=0 $24=25.0 $25=500.0 $26=250 $27=1.000
$28=0.100 $29=0.0 $30=1000.000 $31=0.000 $32=0 $33=5000.0 $34=0.0 $35=0.0 $36=100.0
$37=0 $39=1 $40=0 $41=0 $42=2 $43=1 $44=4 $45=3 $46=0 $56=5.0 $57=100.0 $58=-5.0
$59=500.0 $60=2 $61=0 $62=0 $63=3 $64=0 $65=0 $100=250.00000 $101=250.00000
$102=250.00000 $110=500.000 $111=500.000 $112=500.000 $120=10.000 $121=10.000
$122=10.000 $130=200.000 $131=200.000 $132=200.000 $341=0 $342=30.0 $343=25.0
$344=200.0 $345=200.0 $346=1 $384=0 $392=4.0 $393=1.0 $394=0.0 $398=100 $481=0
$485=0 $486=0 $539=0.0 $673=0.0 $676=15 $680=0 $703=0
```

Each axis: 250 steps a mm, 500 mm/min at most, 10 mm/s², and 200 mm of travel. Homing is off (`$22=0`), and so are soft limits (`$20=0`) and hard limits (`$21=0`). Every axis homes towards positive (`$23=0`): Z first (`$44=4`), then X and Y (`$45=3`), seeking at 500 mm/min (`$25`), locating at 25 (`$24`), and pulling off 1 mm (`$27`).

**`$ES`** describes each setting, in 84 lines and an `ok`: `[SETTING:<id>|<group>|<name>|<unit>|<type>|<format>|<min>|<max>|<0 or 1>|<0 or 1>]`, where the format is a numeric one, such as `###0.000`, or a list of option labels. The session writes each name, and each list of labels, `~` ([The session](#the-session)). Among them:

- **`$10`, *Status report options*,** has a bit for each field a report can carry, and more: **bit 12 asks for reports while it homes**, which the pages read don't say.
- **`$22`, *Homing cycle*,** by bit: bit 0 turns homing on, bit 2 asks for it at the start, and bit 3 makes the homed point the machine's origin, as the documentation's table below has them.
- **`$481`** the interval of automatic reports, 100 to 1,000 ms; **`$676`** what a reset clears; **`$64`** an alarm forced at start; **`$39`** the printable real-time bytes; **`$398`** the planner's blocks; **`$40`** jogs kept within the travel; `$43` to `$46`, homing's passes.
- **No backlash:** no setting's name has the word, and `$$` has no `$160` to `$162`.

**`$EA`** lists the 22 alarms, each as `[ALARMCODE:<n>||<text>]`, and **`$EE`** 68 errors, as `[ERRORCODE:<n>||<text>]`; the session keeps their codes, and writes their text `~`. Those the session met, or the walk-through names, in our words: alarm 2, a target past the soft limits; 3, a reset in motion; 6, a reset while homing; 9, homing that found no switch; 11, homing asked for at the start. Error 5, `$H` with homing off; 7, settings that couldn't be read, so the defaults are put back; 9, a G-code line refused in an alarm or during a jog; 15, a jog past the travel.

## Running it on Windows

**What its README and `-h` say.** Two programs: `grblHAL_sim` is the simulator, and `grblHAL_validator <file>` checks that grblHAL parses a G-code file. The README calls the simulator experimental, a proof of concept under heavy development (plan R14). `grblHAL_sim -h` documents its options: `[options] [time_step] [block_file]`, with

- **`-p <port>`:** a raw telnet server on that port, instead of its stdin and stdout, which are then free for hardware events;
- **`-t <factor>`:** its time, 1.0 by default, and 0 as fast as it can (the README says nothing of it);
- `-r <time>` between reports; `-g <file>` for its responses; `-b <file>` for the blocks, stdout by default; `-s <file>` for the steps, stderr by default; `-e <file>` for its settings, `EEPROM.DAT` by default; `-d <folder>` as its SD card; `-c<char>` a comment's character; `-n`; `-v`; and `-h`;
- and Ctrl-F to shut down cleanly.

**What running it showed,** each started by the probe or a check by hand, in a folder of its own under the spike's `target\`, on a port the system picked, and stopped by its process ID:

- **It listens on every interface,** `0.0.0.0`, not loopback alone.
- **Windows' firewall asked about it.** On its first start with `-p`, at 15:03 on 2026-12-27, the firewall service added two inbound rules, *Block*, named `grblhal_sim`, for TCP and UDP, for the Public profile, which the laptop's Wi-Fi network has: what Windows adds while it asks whether to allow a program (Event 2097 in the firewall's log). The prompt is the owner's to answer, and nothing was changed. Loopback works with the rules in place.
- **Its files:** it keeps its settings in `EEPROM.DAT`, 4,096 bytes, in the folder it runs in, and they outlast its process: `$22=1` was still set after a kill and a restart. In a folder without one it sends `error:7` before its welcome, as it couldn't read its settings and has put back the defaults, and writes the file. With `-p`, it writes nothing on stdout or stderr.
- **A setting reaches the file just after its `ok`,** not before it. *By hand:* killed within 0.2 ms of `$22=1`'s `ok`, it started again with `$22=0` four times of five; killed 7 ms after, or a second after, or once a `?` sent after the `ok` was answered, it kept `$22=1`, ten times of ten. In the probe's fourth run, killed 1.7 ms after `$20=0`'s `ok`, the file was left broken: the next start sent `error:7`, then every setting, at its default, then the welcome.
- **Its stdin:** none of the bytes 0x01 to 0x7e, alone or followed by a newline, changed its reports, and Ctrl-F through a pipe didn't end it within 5 s. The hardware events may want a console's keys; none was tried.
- **Its start:** Windows took from 10 ms to 0.4 s to make its process. A connection tried at once took half a second more, as Windows tries a refused connection again itself, within one try. Its welcome came about a second after the process started.
- **Its welcome goes to the first client alone,** whenever it connects: what it says at start is kept until then. A later client gets none. Bytes sent before it has started are kept and answered after the welcome, in order.
- **One client at a time.** A second connects at once, but waits: nothing it sends is answered until the first closes, and then its `?` is answered at once.
- **Two simulators run at once,** each on its own port in its own folder.
- **Restarting** on the same port, after a kill, works. The link closes within a millisecond of the kill, with Windows' error 10054.
- **`-t 10`** runs ten times faster: the welcome after 96 ms, a 10 mm move at 600 mm/min in 261 ms against 2,072 ms at `-t 1`, and a homing that fails in 3.7 s against 36.8 s.
- **It answers every 20 ms or so:** a line sent just as it reads is answered within a millisecond, and one sent just after, 20 ms later. Lines come back ending in CR LF, and an empty line comes before each welcome.

## How grblHAL talks

This section and the four after it give what the documentation says. Where the simulator differs, [a later section](#where-the-simulator-differs-from-the-documentation) says so.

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

[session.txt](../../spikes/grbl-probe/session.txt) is the probe's fifth run, of 2026-12-27, at `-t 1`, in a fresh folder: 75 s and 1,960 lines, every line received parsed by the probe's parsers and by P2.06's. Each of the four runs before it called for fixes to the probe. Runs 2 to 5 found the same, but for the resets while moving, which vary, and for the fourth run's restart, in 13 below; their timings differ by a few tens of ms, and the figures here are their range. Checks by hand, in PowerShell scripts on the same build, repeated what varied and tried what the probe doesn't: they are marked *by hand*.

**grblHAL's own words are left out of it.** Its `[SETTING:…]`, `[ALARMCODE:…]` and `[ERRORCODE:…]` lines keep their ids, codes, groups, units, types, numeric formats, limits and flags, and their count of fields, but each name, description and list of option labels, grblHAL's text, is written `~`. The probe's recorder does this to every line it receives (`record::clean`), and `grbl-probe --clean` did it to this session, recorded before the rule, changing nothing else but a line of the header that says so.

1. **The welcome.** On connecting to a simulator just started, `error:7`, an empty line, and `GrblHAL 1.1f ['$' or '$HELP' for help]`, about a second after the start. After 0x18 while idle, an empty line and the welcome, 20 ms later.
2. **The build:** `$I` and `$I+`, as [The build](#the-build) gives them.
3. **The settings:** `$$`, `$ES`, `$EA` and `$EE`, as [The build](#the-build) gives them. No backlash settings.
4. **The reports.** `?` gives `<Idle|MPos:0.000,0.000,0.000|Bf:100,1023|FS:0,0|Ov:100,100,100|A:|Sc:|TLR:0>`, `A` and `Sc` empty; `Ov` and `WCO` come again every ten reports or so. 0x87 adds `WCO`, `WCS:G54`, `MPG:0`, `H:0`, `T:0`, `P:0` and `FW:grblHAL`. `$G` gives `[GC:G0 G54 G17 G21 G90 G94 G40 G49 G98 G50 M5 M9 T0 F0 S0.]`, and `$#` the offsets of `G54` to `G59.3`, `G28`, `G30` and `G92`, then `[TLO:…]` and `[PRB:…]`.
5. **Errors repeat.** `X` is `error:2`; the `G4 P0` after it is `error:2` too; an empty line is `ok`; and `G4 P0` again is `ok`.
6. **A move.** `G53 G1 X-1.000 F250`: `ok` in 20 ms; `Run`, then `Idle` 0.7 s later. The feed rises to 180 mm/min and falls to 0 at `$120`'s 10 mm/s², never reaching 250: a 1 mm move at 250 mm/min with that acceleration takes 0.63 s. `FS` reads 0 while the last 0.06 mm are still to go. `Bf`'s first number, the planner's free blocks, is 100 still and 99 with the move queued. `G53 G0` back: the same, at the fastest rate.
7. **Jogs.** A 1 mm `$J=G53 G21 X… F250`: `Jog`, then `Idle` 0.7 s later. A 20 mm jog with 0x85 once 1 mm along: `Idle` 0.44 to 0.49 s after, about 1 mm on, about the 0.42 s and 0.87 mm that slowing from 250 mm/min at 10 mm/s² takes; the five reports after the same. A 20 mm jog with 0x85 sent within a millisecond of its line: `ok`, and no motion at all, three times of three.
8. **Feed holds.** `!` 1 mm along a 20 mm `G1` at 250 mm/min: `Hold:1`, then `Hold:0` 0.50 to 0.55 s later, 1.27 to 1.31 mm on. Then `~`: an empty `[MSG:]`, `Run`, and `Idle` at the target, with no alarm. 0x18 at `Hold:0`: the welcome 20 ms later, and `Idle` at the same `MPos`, with no alarm. 0x18 while a report still says `Hold:1`: `Idle`, no alarm, where the axis had slowed to. After each, the five reports after `Idle` the same. *By hand:* 0x18 at `Hold:0`, ten times of ten, and at `Hold:1`, five of five, the same.
9. **An alarm.** 0x18 once 1 mm along a `G1` or a jog stops it at once, but alarms only sometimes: `ALARM:3`, then `[MSG:'$H'|'$X' to unlock]` and `Alarm`. In runs 2 to 5, three of 40: one of 24 during a `G1`, and two of 16 during a jog. *By hand*, with the reset at no set point of the simulator's 20 ms turn, about half of 15. The probe resets just as a report comes, so at much the same point of its turn each time. `$X` gives `[MSG:Caution: Unlocked]` and `ok`.
10. **Homing.** `$H` with `$22=0` is `error:5`; `$22=1` is `ok`, and kept. Then `$H`: a report saying `Home` pushed within 42 ms; the first `?` answered; then no answer to any of about 150 more, one every 250 ms, nor after. After 37 to 42 s, `ALARM:9`: Z found no switch within 1.5 times `$132`, at `MPos` Z 300, having homed towards positive as `$23=0` says. About 110 ms later the controller resets itself: an empty line, the welcome, and `[MSG:'$H'|'$X' to unlock]`, in `Alarm`. `$H` gets no `ok` or error. **This build simulates no limit switches,** so every homing fails: where homing ends can't be seen.
11. **A reset while homing.** With `$10`'s bit 12 set, `?` is answered while it homes, every 60 ms or so. `$H` from `Alarm` at Z 300: no report pushed this time; then Z counts up from 0, at the seek rate, so the cycle sets the axis it homes to 0 as it starts. 0x18 once Z is 1 mm along: `ALARM:6`, then the welcome 0.11 to 0.12 s later and `[MSG:'$H'|'$X' to unlock]`; `Alarm`, at `MPos` where the cycle had reached, the five reports after the same. A move then is `error:9`; after `$X`, it is taken. *By hand:* five of five the same.
12. **Soft limits.** `$20=1` is `ok` with homing on. Then, with no axis homed, a jog to X 1, past 0, and one to X −201, past −200, were both taken, and a `G1` to X 1 moved there: soft limits don't act until an axis is homed, so which way the travel runs can't be seen either.
13. **Reconnecting.** Once a report is answered after the last setting's `ok`, the probe kills the process: the link closes within 2 ms, Windows' error 10054. Started again on the same port and in the same folder: connected half a second later, the welcome about a second after the start, `Idle` at `MPos` 0,0,0, and `$22=1` kept. Homing on doesn't make it start in alarm: `$22`'s bit 2, homing needed at start, is off. The fourth run killed it without waiting, 1.7 ms after `$20=0`'s `ok`, and lost every setting ([Its files](#running-it-on-windows)).
14. **Sharing.** A second client, `b`, connects while `a` is served, hears nothing, and its `?` goes unanswered. Once `a`'s connection closes, `b`'s `?` from before is answered within 25 ms, with no welcome. `a`, connecting again meanwhile, is served once `b` closes, again with no welcome. A second simulator, `c`, on a port of its own and in a folder of its own, runs beside the first: its welcome a second after its start, and both answer.

## The walk-through's checks

The eight checks of [the walk-through](../hal-walkthrough/stage.md#for-p014), as P0.14's notes number them, each answered where the session can, with a test P2.07 can make of it.

| Check | What the simulator showed | A test for P2.07 |
|---|---|---|
| 1. The sign of the travel, and where homing ends, with `$27` | **Not on this build.** It simulates no limit switches, so every `$H` fails, `ALARM:9`, after about 40 s; and soft limits don't act until an axis is homed. All it shows: with `$23=0`, homing goes towards positive `MPos`, and it sets the axis it homes to 0 as it starts | On the simulator, `home` ends in `Alarm`, with `ALARM:9`'s text; the travel's sign and `home`'s point stay with the fake, as ADR-0026 guesses them, until a real stage |
| 2. A long `$J=` jog stopped promptly by 0x85 | **Yes:** `Idle` within half a second, about 1 mm on at 250 mm/min, as the acceleration gives. 0x85 sent with the jog's line cancels it before it moves | `stop_jog` during a long jog: `Idle` within a second, and the position then still; `stop_jog` just after `jog`: no motion |
| 3. `!`, then 0x18 once a report says `Hold:0` | **Yes:** `Idle` at the same `MPos`, without an alarm or `$X`, every time | `halt` during a move: `Idle`, at the position the hold stopped at, and moves taken after it |
| 4. Backlash settings in `$$` and `$ES` | **None:** no `$160`–`$162`, and no setting named for it | `capabilities` and `backlash` read nothing of grblHAL's own: the driver's compensation is the only one |
| 5. The states during a jog, a move, homing and a hold | **As the table reads them:** `Jog`; `Run`; `Home`, pushed as homing starts from `Idle`; `Hold:1`, then `Hold:0`, then `Run` after `~`; `Idle` after each, and `Alarm` after an alarm. No `Run:1` or `Run:2` came | `reading`'s state through each, played back from the session |
| 6. Reconnecting after a killed process | The link closes at once. Started again: the welcome a second after the start, to the first client only; `Idle` at 0,0,0, and no alarm; its settings kept, once a report was answered after the last was set | `Disconnected` when the process is killed; `Reconnected` once it runs again, without counting on the welcome; the position read again, not kept |
| 7. `MPos` still once a report says `Idle` | **Yes,** every time: after 0x85, `~`, and 0x18 at `Hold:0` and `Hold:1` | `wait`'s reading after a jog, a move and a halt, and the readings after it the same |
| 8. 0x18 while homing alarms, `ALARM:6` | **Yes,** every time: then the welcome, `Alarm`, `MPos` where the cycle had reached from 0, a move refused with `error:9`, and `$X` unlocking it | `halt` while homing: `Alarm`, and `wait` a `Hardware` error; on this build `home` can't bring it out, as homing fails |

**None of these needs the HAL to change.** The amended `halt` holds: a reset while homing alarms, and the position after it is no position the HAL could vouch for. `halt`'s order, a hold until `Hold:0` and then a reset, never alarms. A reset while moving alarms only sometimes, and the HAL never sends one.

## Where the simulator differs from the documentation

- **`$I+` gives the same lines as `$I`;** the wiki says it adds some.
- **No `?` is answered while it homes, and none is queued:** none of about 150 after the first was answered, during the cycle or after it. The wiki says they are queued. With `$10`'s bit 12, which `$ES` names and the pages read don't, they are answered.
- **A homing that fails resets the controller,** after its `ALARM:9`, and its `$H` gets no answer.
- **A reset in `Hold:1` doesn't alarm;** grbl 1.1's wiki says it does.
- **A reset while moving alarms only sometimes,** depending on when in the simulator's turn it comes; the wiki says it always does, `ALARM:3`.
- **0x85 sent with a jog's line cancels the jog before it moves;** the wiki says it is ignored unless the state is `Jog`. The simulator reads the line and the byte in the same turn.
- **Soft limits don't act until an axis is homed;** the pages read don't say so.
- **The welcome goes to the first client alone,** whenever it connects, as grblHAL's wiki warns: senders shouldn't count on it.
- **The report's `T` and `P` fields,** and `[NVS STORAGE:…]` in `$I`, are on none of the pages read.
- **An empty `[MSG:]`** comes on resuming a hold with `~`.

## ADR-0026's guesses

[ADR-0026](../adr/0026-the-grblhal-driver-its-links-its-protocol-and-its-stand-ins.md)'s fake guesses eight things until this session settles them:

| Guess | The session |
|---|---|
| 1. Homing leaves `MPos` at a home the test names, 0 by default | **Not seen:** no switches. A cycle sets the axis it homes to 0 as it starts |
| 2. Each axis's travel runs from 0 towards minus, or plus where its bit in `$23` is set, for the soft limits | **Not seen:** soft limits don't act until an axis is homed |
| 3. A homing that fails alarms, then restarts with its welcome, and `$H` gets no answer | **Right:** `ALARM:9`, then an empty line, the welcome and `[MSG:'$H'|'$X' to unlock]` about 110 ms later, in `Alarm`; no answer to `$H` |
| 4. A target past the soft limits alarms, `ALARM:2` and `[MSG:Reset to continue]`, with no answer before a reset | **Not seen,** for the same reason as 2: the target was taken |
| 5. A reset in `Hold:1` alarms, `ALARM:3` | **Wrong:** `Idle`, no alarm, where the axis had slowed to |
| 6. The `?`s asked while it homes get one report once it ends | **Wrong:** none, unless `$10`'s bit 12 asks for reports while homing |
| 7. A block moves at its speed from start to end, slowing only for a hold or a jog's cancel | **Wrong:** a block speeds up and slows down at `$120` at its ends: a 1 mm move at 250 mm/min peaks at 180 mm/min |
| 8. grbl 1.1 refuses `$I+` with `error:3` | **Not seen:** the simulator is grblHAL, and takes `$I+` |

## Plan §7.4's questions

- **Two simulators run at once,** each on its own port and in its own folder, so the tests that start one can run at once.
- **A simulator serves one client at a time.** A second connects, but waits until the first closes, so each test gives its simulator one client, and closes it before another connects.

## For P2.06, P2.07 and P2.19

- **The build comes with homing off,** `$22=0`: `capabilities` reads no homing, and `$H` is `error:5`, until `$22=1` is set.
- **Homing always fails on this build,** after about 40 s at `-t 1`, and leaves the controller in alarm. So with homing on, a stage the HAL puts in alarm can't leave it on the simulator, as the driver sends `$X` only for a stage that doesn't home: a test that alarms it starts a fresh simulator after, or sends `$X` itself, as the probe does. With homing off, `$22=0`, the stage doesn't home, and `home` unlocks it where it stands, sending `$X` where the controller is in alarm (P2.28). `-t 10` makes the failure take 4 s, and a smaller `$132` shortens the search too.
- **After a reset, wait for the welcome** before asking for a report: a `?` sent just after 0x18 may go unanswered.
- **The welcome comes about a second after the start,** past P2.06's half-second listen, and only to the first client: the driver's 0x87 and `$I+` don't depend on it.
- **Each simulator keeps its settings** in `EEPROM.DAT` in the folder it runs in: a test that wants the build's defaults starts in a fresh folder, and gets `error:7` before the welcome.
- **Before killing a simulator,** wait for a report answered after the last setting's `ok`: a kill before then can lose the setting, or break the file, and the next start comes up with the defaults.
- **Its first start may bring Windows' firewall prompt,** which is the owner's to answer; loopback works either way.

## What the simulator can't show

For P2.06 and P2.07, which test these against a fake, and for the stage, once there is one:

- **A serial port's timing:** its baud rate, the receive buffer filling, and characters lost. TCP on loopback delivers at once and in order.
- **The controller's USB serial dropping out,** and coming back with the controller still powered, its position kept.
- **A real stage's limits and stalls:** switches that bounce, a stall the steppers can't detect, the stage's own backlash.
- **Homing that succeeds,** and so where homing ends, which way the travel runs, and soft limits acting: this build simulates no limit switches.
- **Real time:** the simulator keeps approximate time on a loaded laptop, so its timings are no controller's.
