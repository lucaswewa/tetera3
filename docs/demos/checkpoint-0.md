# Checkpoint 0

What M0 delivered, shown on the laptop, without the camera or grblHAL's simulator: P0.04 waits for the MIChrome 20 to be attached ([phases/m0.md](../phases/m0.md)), and P0.06's run for the owner's simulator. The contracts are frozen at `1.0.0-alpha.1` without them, and what either finds comes after the freeze, under [plan §7.5](../plan.md#75-changing-a-frozen-interface). The orchestrator runs this script and records what it saw in [notes/P0.14.md](../notes/P0.14.md#checkpoint-0), and the owner runs it later ([plan §6.1](../plan.md#61-milestones-waves-and-phases)).

Each step is a PowerShell command, then what it should show. It takes about ten minutes, most of it the documentation's first build.

## Before you start

A PowerShell window, in the checkout, on `main` with M0 merged:

```powershell
Set-Location D:\repos\tetera3
```

```powershell
git status --short --branch
```

**Shows** `## main...origin/main`, and nothing more.

If `cargo xtask doctor`, below, shows under 4 GB of memory free, set this before the builds (plan §7.4):

```powershell
$env:CARGO_BUILD_JOBS = 2
```

## 1. The doctor

```powershell
cargo xtask doctor
```

**Shows** four groups, Tools, GPU and power, Memory and disk, and Devices, each line `ok`, `warn` or `MISSING`, and at the end:

```text
Everything needed now is here.
```

A `MISSING` or `warn` line says which phase needs it, or that the change is the owner's. In a new PowerShell window on 2026-12-22, every Tools line was `ok`, and these weren't:

- `MISSING`: `tucsen sdk` and `michrome 20` (from P0.04, which waits for the camera); `grbl simulator` (from P0.06, until the owner builds it); and `serial ports` (from P2.20).
- `warn`:
  - `memory`, as it is;
  - `pylon emulator`, `build folder` and `long paths`, each a change for the owner to make if they choose.

**Use a window opened after the installs.** The installs and user-level settings of 2026-12-21 and -22 made `python`, `cmake`, `nasm`, `gh` and `sccache` `ok`. A window opened before them keeps the environment it started with: it shows `python`, `nasm`, `gh` and `sccache` as `MISSING`, ends "Needed now and missing: gh.", and exits 1. Open a new one.

## 2. The quick gate

```powershell
cargo xtask gate quick
```

**Shows** a table of five steps: formatting, clippy, layers, clock, and the tests of the changed crates. On `main` no crate has changed, so the tests are skipped:

```text
| tests of the changed crates | Skipped: no crate changed | 0.2 s |

**Passed** in 3.2 s: 5 steps, 0 failed, 1 skipped.
```

The times differ. The first run on a fresh checkout builds clippy's view of the workspace, which takes some minutes. The last line names the summary it wrote, under `target\gates\`.

## 3. The measurements

```powershell
code docs\hardware\README.md docs\hardware\basler.md docs\hardware\allied-vision.md docs\hal-walkthrough\stage.md
```

**Shows** the four files in VS Code; Ctrl+Shift+V shows each as it reads on GitHub.

- **`README.md`** indexes the devices measured: Basler's and Allied Vision's simulated cameras, by P0.05; the MIChrome 20 and the laptop itself, which wait for P0.04; and grblHAL's controller, P0.06's, read from its documentation, with its simulator's run waiting.
- **`basler.md`** is pylon on its camera emulator, and **`allied-vision.md`** is Vimba X on its Camera Simulator. Each holds the SDK on the laptop, every feature of each simulated camera, its grab rates, its checks, what its simulator can't show, and what the HAL's draft lacked.
- **`stage.md`**, the stage's walk-through, ends with **For P0.14**: what the stage took from grblHAL's documentation, a homing halted left in alarm, and the eight checks that wait for P0.06's run on the simulator.

What the camera took from them is in [hal-walkthrough/camera.md](../hal-walkthrough/camera.md), and in ADR-0008's [What P0.14 changed](../adr/0008-the-hardware-abstraction-layer-its-shared-rules-and-the-camera.md#what-p014-changed).

## 4. The contracts' documentation

```powershell
cargo doc -p tetera-ext-api --open
```

**Shows** the documentation being built for `tetera-ext-api` and every crate it depends on, then the crate's front page in the default browser, `target\doc\tetera_ext_api\index.html`.

- **The page** is headed "Crate tetera_ext_api", and begins with "The one door through which everything plugs in". Its second paragraph begins "**Frozen** at the extension API's `1.0.0-alpha.1`", as each contract's page does. It links each contract it re-exports: core, hal, node, data, ui, job and workflow, then its prelude.
- **The hal link** opens the HAL: its traits `Camera`, `Stage`, `Illumination` and `ObjectiveTurret`, a fake of each, and each kind's contract suite.

The first build takes a few minutes; later ones take seconds.

## 5. The component gallery

The app's dev server, Vite, on port 5080 ([CLAUDE.md](../../CLAUDE.md#code)). In the same window:

```powershell
Set-Location web
```

```powershell
npm ci
```

**Shows** `added 274 packages` and `found 0 vulnerabilities`.

```powershell
npm run dev
```

**Shows** `VITE v8.4.1 ready` and `Local: http://localhost:5080/`. Vite holds the window while it runs. If it says the port is in use, something else has 5080: close that first.

In a second PowerShell window:

```powershell
Start-Process "http://localhost:5080/#/dev/gallery"
```

Open the address in a new tab, as this does, or reload after changing it. Until P1.11's router, the page picks the gallery only as it loads, so typing `#/dev/gallery` into a tab already open at `/` keeps the placeholder.

**Shows** the default browser at the **Component gallery**:

- the Theme and Accent selects at its head;
- then Buttons, Fields with units, Number steppers, Selects and the rest, each component in each of its states.

In **Theme**, choose **Light**, then **Dark**. The page turns from a light surface to a dark one, every component legible in both, its accent magenta. Choose **System** to leave it as it was.

To stop Vite, press Ctrl+C in its window, and `Y` if it asks to end the batch job. Then:

```powershell
Set-Location ..
```

## What's left out until the camera and the simulator

The MIChrome 20's own step waits for P0.04, and grblHAL's simulator's for P0.06's run. Both come after the contracts' freeze: what either finds that a contract must change is a phase of its own, run while no phase that uses that contract is in progress, which bumps the API's version ([plan §7.5](../plan.md#75-changing-a-frozen-interface)).

- **Once the camera is attached,** Checkpoint 0 adds `docs\hardware\tucsen.md` and `docs\hardware\host.md` to step 3, and P0.04's notes give the probe's command.
- **Once the simulator runs,** P0.06's `docs\hardware\grblhal.md` joins step 3, and its notes give the probe's command and what it found for each of the walk-through's checks.
