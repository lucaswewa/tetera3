# genicam-probe

P0.05's spike: it loads pylon's and Vimba X's C libraries, checks that their simulated cameras
are on, saying how to turn them on when they aren't, and measures what they offer, for the
HAL's review and for the drivers' tests. What it found
is in [docs/hardware/basler.md](../../docs/hardware/basler.md) and
[docs/hardware/allied-vision.md](../../docs/hardware/allied-vision.md); how it was built, in
[docs/notes/P0.05.md](../../docs/notes/P0.05.md).

It stands outside the workspace, with its own `Cargo.lock` and `target`, and depends on
`libloading` alone.

## Running it

```powershell
cargo build --release
$probe = '.\target\release\genicam-probe.exe'
$env:PYLON_CAMEMU = '2'      # pylon's emulator: two cameras, in this shell only
& $probe pylon list
& $probe vimba list
```

`genicam-probe help` lists the commands. Each takes `pylon` or `vimba` first, then
`--camera ID` to pick a camera: pylon's serial number, or Vimba X's camera id. Without it the
probe opens the first simulated camera, never a real one.

| Command | What it does |
|---|---|
| `list` | The library found, its version, the transport layers, the cameras |
| `features [--all]` | The HAL's features as a table; `--all` names every feature, by type |
| `grab [--seconds S] [--format F]... [--full]` | Grabs and measures, in each format given; `--full` at the largest size |
| `checks` | Automatic `Once`, the software trigger, rates against exposure and limits, changes while grabbing, ROI, binning |
| `colours` | A frame in each 8-bit mono, Bayer and RGB format, saved as a BMP, with the mean colour of each eighth |
| `image` | Whether the camera shows our image instead of its test pattern |
| `share` | Whether a second opener gets the camera: here, in another process, and after the holder is killed |
| `faults` | pylon only: frames the emulator fails on request, and its simulated unplugging |

Frames are saved under `target\probe`; `--out DIR` puts them elsewhere. The `image` run on
Vimba X makes a copy of the Camera Simulator TL there, with its own configuration, and
changes nothing under `Program Files`.

## The SDKs' variables

None is needed where the SDKs are installed in their default folders. The probe reads:

| Variable | What for |
|---|---|
| `TETERA_PYLON_LIBRARY`, `TETERA_VIMBA_LIBRARY` | The DLL's full path. When set, the only place looked |
| `PYLON_DEV_DIR` | pylon's `Development` folder, set by its installer: the DLL is in `..\Runtime\x64` |
| `VIMBA_X_HOME` | Vimba X's folder, set by its installer: the DLL is in `api\bin` |
| `PYLON_CAMEMU` | How many cameras pylon's emulator makes, read when pylon starts in the process |

## Tests

`cargo test` runs the unit tests, which load no SDK. The tests that open a simulated camera
run only with their variable set:

```powershell
$env:TETERA_PYLON = '1'; $env:PYLON_CAMEMU = '1'; cargo test --test simulated
$env:TETERA_VIMBA = '1'; cargo test --test simulated
```
