# grbl-probe

P0.06's spike: what a grblHAL controller says and does, recorded from grblHAL's own simulator over TCP, for P2.06's protocol and fake while the stage isn't connected. What it found is in [docs/hardware/grblhal.md](../../docs/hardware/grblhal.md); the session it recorded is [session.txt](session.txt).

## The simulator

It is built with grblHAL's Web Builder (driver *Simulator*, board *Windows*), and the zip's `.exe` files are unpacked into `spikes\grbl-probe\sim\` in the main checkout, which git ignores; the hardware file names the build of 2026-12-27 by its hashes. The probe looks there, from a worktree too, as `cargo xtask doctor` does. It never opens a serial port.

Each simulator runs with `-p <port>`, in a folder of its own under `target\sim-run\`, where it keeps its settings in `EEPROM.DAT` and its output goes to `output.txt`. The probe stops each by its process ID. It listens on every interface, so the first time it runs, Windows' firewall may ask about it: that is the owner's to answer, and loopback works either way.

## Running it

From this folder:

```powershell
cargo run
```

It starts the simulator on a port the system picks, runs every step, and writes `session.txt`; a second simulator, for the last step, takes another port the system picks. `--port <n>` takes a port of your own, such as one from 5001 to 5009 for a check by hand, `--sim <folder>` another simulator, and `--out <file>` another session file. What it found is printed, and noted in the session as `found:` lines. It takes about two minutes, most of it a homing that fails.

Each step waits for what it depends on, a line or a report that says so, never for a set time; its deadlines are safety nets. The steps:

1. **The welcome,** on connecting and after a soft reset while idle.
2. **The build:** `$I` and `$I+`.
3. **The settings:** `$$`, with `$ES`, `$EA` and `$EE`.
4. **The reports:** `?` and `0x87`, then `$G` and `$#`.
5. **Errors:** an error, and the lines after it.
6. **A move:** a 1 mm `G53 G1` and `G53 G0` back, after `$X` if it starts in alarm.
7. **Jogs:** a 1 mm jog to a target in machine coordinates; a long one cancelled by `0x85` once 1 mm along; and three long ones, each with `0x85` sent at once after it.
8. **Feed holds:** `!` until `Hold:0`, then `~`; `!` until `Hold:0`, then `0x18`; and `!`, then `0x18` while a report still says `Hold:1`.
9. **An alarm:** `0x18` once 1 mm along, six times during a `G53 G1` and four during a jog, with `$X` after each that alarms.
10. **Homing:** `$H` with homing off, then on; whether a report is pushed, how many `?` are answered, how it ends, and where.
11. **A reset while homing:** with `$10`'s bit 12, which `$ES` lists as asking for them, reports come while it homes, so `0x18` waits for one 1 mm along; then the alarm, and what a move then needs. `$10` is put back after.
12. **Soft limits:** `$20=1`, a jog past each end of X's travel, and a move past the end at 0. `$20` is put back after.
13. **Reconnecting:** the simulator killed, once a report is answered after the last setting's `ok`, and started again in the same folder.
14. **Sharing:** a second client while the first is served, and once it closes; the first connecting again meanwhile, and served once the second closes; and a second simulator beside the first.

## The session file

One entry a line: the seconds since the start, to the µs; the link, `a` (`b` is a second client, `c` a second simulator); a mark; and the text.

| Mark | |
|---|---|
| `>` | a line sent |
| `*` | a real-time byte sent, such as `?`, `!`, `~`, `\x18` or `\x85` |
| `<` | a line received |
| `#` | the probe's note: a step, a refusal, or what it `found:` |

A byte outside printable ASCII is written `\xHH`, and a backslash `\\`. The lines starting `#` with no time are the header. `record::Entry::parse` and `record::unescape` read it back.

**grblHAL's own words are left out.** grblHAL answers `$ES`, `$EA` and `$EE` with `[SETTING:…]`, `[ALARMCODE:…]` and `[ERRORCODE:…]` lines, whose names, descriptions and option labels are its text, GPL-3.0-or-later. On those lines every field with a letter in it, or a byte past ASCII, is written `~`, but a setting's unit, its fourth field. The ids, codes, groups, units, types, numeric formats, limits and flags stay, and so does each line's count of fields, so the lines still parse. The recorder does this to every line it receives (`record::clean`), and the header says so. A session written before the rule is cleaned in place, changing nothing else but a line of the header that says so:

```powershell
cargo run -- --clean session.txt
```

## Its checks

The workspace's gates don't build spikes, so before each commit, here:

```powershell
cargo fmt --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

The unit tests read recorded text, or talk to a fake controller over pipes, and never start the simulator. `tests\session.rs` parses every line `session.txt` received, and checks that none of grblHAL's words are left in it. The test that does, `tests\simulator.rs`, runs only with `TETERA_GRBL_SIM=1`, on a port the system picks:

```powershell
$env:TETERA_GRBL_SIM = "1"; cargo test --test simulator
```
