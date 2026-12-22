# grbl-probe

P0.06's spike: what a grblHAL controller says and does, recorded from grblHAL's own simulator over TCP, for P2.06's protocol and fake while the stage isn't connected. What it found is in [docs/hardware/grblhal.md](../../docs/hardware/grblhal.md); the session it recorded is [session.txt](session.txt).

## The simulator

The owner builds it with grblHAL's Web Builder (driver *Simulator*, board *Windows*) and unpacks the zip's `.exe` files into `spikes\grbl-probe\sim\` in the main checkout, which git ignores. The probe looks there, from a worktree too, as `cargo xtask doctor` does. It never opens a serial port.

Each simulator runs with `-p <port>`, in a folder of its own under `target\sim-run\`, where its output goes to `output.txt`.

## Running it

From this folder:

```powershell
cargo run
```

It starts the simulator on port 5006, a second one on 5007, runs every step, and writes `session.txt`. `--port <n>` takes another port, `--sim <folder>` another simulator, and `--out <file>` another session file. What it found is printed, and noted in the session as `found:` lines.

The steps: the welcome, on connecting and after a soft reset; `$I` and `$I+`; `$$`, with `$ES`, `$EA` and `$EE`; `?` and `0x87`; an error and the lines after it; a 1 mm `G53 G1` and `G0` back, after `$X` if it starts in alarm; a 1 mm jog to a target in machine coordinates, a long one cancelled by `0x85` once moving, and one cancelled at once; a feed hold resumed with `~`, and one followed by a soft reset; a soft reset while moving, then `$X`; homing with `$H`, timed; a soft reset partway through another, and what a move then needs; the simulator killed and started again; a second client; and a second simulator.

## The session file

One entry a line: the seconds since the start, to the µs; the link, `a` (`b` is a second client, `c` a second simulator); a mark; and the text.

| Mark | |
|---|---|
| `>` | a line sent |
| `*` | a real-time byte sent, such as `?`, `!`, `~`, `\x18` or `\x85` |
| `<` | a line received |
| `#` | the probe's note: a step, a refusal, or what it `found:` |

A byte outside printable ASCII is written `\xHH`, and a backslash `\\`. The lines starting `#` with no time are the header. `record::Entry::parse` and `record::unescape` read it back.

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

The unit tests read recorded text, or talk to a fake controller over pipes, and never start the simulator. The test that does, `tests\simulator.rs`, runs only with `TETERA_GRBL_SIM=1`, on a port the system picks:

```powershell
$env:TETERA_GRBL_SIM = "1"; cargo test --test simulator
```
