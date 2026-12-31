# Checkpoint C

What M3 delivered, shown on the laptop: the instrument calibrated and focused on the simulator, as the OpenFlexure Microscope is. A first-run wizard calibrates the stage's z direction and range, the camera on an empty slide, its darks with the light off, and the camera–stage mapping. A double-click on the live image then moves there; autofocus focuses; z-stacks basic and smart are taken. Settings runs each calibration again on its own, and the wizard again. The mapping and the backlash are measured on grblHAL's simulator too, and the camera's own calibration runs on the Alvium ([phases/m3.md](../phases/m3.md)). The orchestrator runs this script and records what it saw in [notes/P3.11.md](../notes/P3.11.md#checkpoint-c), and the owner runs it later ([plan §6.1](../plan.md#61-milestones-waves-and-phases)).

The script takes the checkpoint's seven steps in order. Steps 1 to 5 each say what to do by pointer, then by keyboard alone, then what it shows. Steps 1 to 4 run on one server, one after another, as one person takes them from tab to tab: take them by pointer, then from nothing again by keyboard ([Again by keyboard](#again-by-keyboard)). Step 6 is taken at the camera, and step 7 waits for the stage. The end-to-end tests in `web/e2e/checkpoint-c/` take steps 1 to 6, by pointer and by keyboard ([The end-to-end tests](#the-end-to-end-tests)). After the seven steps come the tests and the baseline.

**The simulator's conditions.** Step 1 starts with nothing calibrated, on a simulated instrument that needs every calibration, as P3.08 lets it be made: its camera turned 30° on its mount and mirrored, its light uneven, its image darker towards the corners and cast warm, six specks of dust on its optics and some on the slide, a fixed pattern and hot pixels in its sensor, and its focus drifting slowly; its stage's z reversed, its x and y travel ending a few hundred micrometres from the middle, and play in x and y. They are the device's settings, kept in [configs/checkpoint-c/](../../configs/checkpoint-c/), and copied into the data root before the first start ([P3.11's notes](../notes/P3.11.md#the-conditions) say why each is chosen).

**What it opens.** Steps 1 to 4 open no device: the camera, the stage and the light are the server's own simulators. Step 5 runs grblHAL's simulator, which listens on every interface, so Windows Firewall may ask about it on its first start: the answer is the owner's, and loopback, all step 5 uses, works either way ([grblhal.md](../hardware/grblhal.md#running-it-on-windows)). Step 6 streams the Alvium, with the owner's word. Every step changes nothing outside the checkout's `target\`.

It takes about an hour and a half, without the time a first build takes: steps 1 to 4 about half an hour by pointer and as long again by keyboard, as each calibration takes its time on the simulator ([The baseline](#the-baseline)); step 5 a quarter of an hour, and step 6 a quarter of an hour with the owner.

## Before you start

A PowerShell window, in the checkout, on `main` with M3 merged:

```powershell
Set-Location D:\repos\tetera3
```

```powershell
git status --short --branch
```

**Shows** `## main...origin/main`, and nothing more. Run before P3.11 is merged, in its worktree, it shows its branch, `p/3.11-checkpoint-c`, instead.

If `cargo xtask doctor` shows under 4 GB of memory free, set this before the builds (plan §7.4):

```powershell
$env:CARGO_BUILD_JOBS = 2
```

**The app,** built for the server to serve it:

```powershell
Set-Location web
```

```powershell
npm ci
```

```powershell
npm run build
```

**Shows** Vite's list of what it wrote to `dist\`, ending `✓ built in` and a time.

```powershell
Set-Location ..
```

**The server,** the plain `tetera-server`, built once for every step:

```powershell
cargo build -p tetera-server
```

**The folders an earlier run left,** removed, so that each step starts from nothing. Each step's configuration in `configs\` keeps its data, settings and log in a folder of its own under `target\`, away from `C:\ProgramData\Tetera`:

```powershell
Remove-Item -Recurse -Force target\checkpoint-c, target\grblhal-simulated, target\allied-vision-alvium -ErrorAction SilentlyContinue
```

A second PowerShell window, in the same folder, for the commands that go beside a running server. Each step starts the server in the first window, where it holds the window until **Ctrl+C** stops it. Before each step's server starts, the one before it must have stopped, as each serves on port 5000:

```powershell
Get-NetTCPConnection -LocalPort 5000 -State Listen -ErrorAction SilentlyContinue
```

**Shows** nothing once the port is free.

**A browser that hasn't opened the app,** as the wizard opens by itself only where it hasn't been put off: a private window, **Ctrl+Shift+N** in Edge or Chrome, keeps nothing from before.

**The status indicator reads the host too:** each server checks the data root's disk, the memory and the GPU. While the laptop is short of memory, as it is while other work builds, or of disk, the indicator says **Degraded** or **Fault** for the host alone, and its details name the memory or the disk.

## 1. Calibrated from the wizard

The simulator's conditions, copied into the data root's settings, then the server with [configs/checkpoint-c.toml](../../configs/checkpoint-c.toml): the simulated camera, stage and light, with nothing calibrated:

```powershell
New-Item -ItemType Directory -Force target\checkpoint-c\settings | Out-Null
```

```powershell
Copy-Item configs\checkpoint-c\device.sim-camera.json, configs\checkpoint-c\device.sim-stage.json target\checkpoint-c\settings\
```

```powershell
cargo run -p tetera-server -- --config configs/checkpoint-c.toml
```

**Shows** the server's log at Info: the stage, the light and the camera made, each a simulator's, then `tetera-server: listening on http://127.0.0.1:5000`.

Open `http://localhost:5000/` in the private window. The wizard opens at once, **Welcome to your microscope**, over the View tab, and lists its four tasks: **The stage’s z direction**, **The stage’s range**, **The camera** and **Camera to stage**.

**By pointer:**

1. **Start.** On **The stage’s z direction**, click **Move z up**. The stage moves z up by 100 µm and back, and the wizard asks **Which way did the stage go?**. It says what the simulator's carriage did, as it can't be watched: `On the simulator, which can’t be watched, its carriage went down by 100 µm.` Click **Down**, then **Next**.
2. On **The stage’s range**, click **Measure the range**: the stage runs to each end of x and y, then to their middle, where it sets its zero. Then **Next**.
3. On **The camera**, which wants an empty slide in the light, click **Take the specimen off**: on the simulator the wizard takes it off itself. Look at the live image in the step, the empty slide as the conditions make it. Then click **Calibrate the camera**. It sets the exposure, takes the white balance, the flat and the background, then switches the light off for the darks and on again. Then **Next**.
4. On **Camera to stage**, click **Put the specimen back**, then **Autofocus**, then **Map the camera to the stage**: the stage moves the sample in a pattern of small moves, and the mapping is fitted to what the image did. Then **Next**.
5. On **Calibration: what was found**, read each task's findings, then **Finish**.
6. **Settings**, then **Calibration** in its sections.
7. **Settings › Simulation**, **Remove sample**; then **View**, the empty slide live; then **Settings › Simulation**, **Load sample**.

**By keyboard:** in the wizard, **Tab** and **Shift+Tab** move between its buttons, and **Enter** presses one, **Up** and **Down** among them. The tabs change by **Shift+↓** and **Shift+↑**, from anywhere but a field, and Settings' sections by **Tab** to the section's link and **Enter**; in Settings › Simulation, **Tab** to **Remove sample**, **Enter**.

**Shows:**

- **Before the camera's calibration,** the empty slide in the camera step's live image is uneven and cast warm: darker towards the corners and to one side, yellower than white, with six dark specks that stay where they are as the stage moves, the dust on the optics. A frame's darkest part is about a fifth darker than its mean.
- **Each task** says it is done: `Confirming the z direction: done`, `Measuring the range: done` and `The zero is set at the middle.`, `Calibrating the camera: done`, then `Autofocus: done` and `Mapping the camera to the stage: done`.
- **What was found:** each of the four tasks **Calibrated**, and what it found: `A move up went down.` and `The stage’s z is inverted.`; x and y each from an end found in the image to the other, about 1,200 and 1,000 µm of travel; the camera's exposure, about 15.9 ms at a gain of 1, each of its steps, `One master dark.` and `The flat applies, with its dark.`; `A pixel is 0.24x µm on the stage.`, `The image is turned 30.0° against the stage, and mirrored.`, and the fit's residual, with the moves it left out where they took up the stage's play, such as `3 moves were left out: it took up the stage’s play.`
- **Settings › Calibration** shows each of the four `Calibrated on <date>, <time>.`, when it was made, and what it found.
- **The live view is even and white:** the vignetting, the light's unevenness, the warm cast and the dust on the optics are gone, the empty slide a flat light grey to the eye. The end-to-end test measures it: no part of the frame more than 2 % from its mean, and red and blue each within 2 % of green ([The end-to-end tests](#the-end-to-end-tests)).

## 2. Double-click to move

On Control, the live image of the sample, the camera turned 30° on its mount and mirrored.

**By pointer:** click **Control**. Double-click on a blob away from the image's middle, a fifth of the way across from its left edge and a quarter of the way down from its top. Then press `c`, and click **Gallery**.

**By keyboard:** a double-click has no key. The arrow keys jog the stage, 100 µm a press, a quarter of the view, which brings a blob near the middle but no nearer; to bring it within 2 %, its move has to be worked out from the mapping and typed into **Move to**, as the end-to-end test works it out from the mapping's record ([P3.11's notes](../notes/P3.11.md#left) leave a key for it to a later phase). **Tab** to **Fill in where it is**, **Enter**, then **Shift+Tab** back to x, type its new value, **Tab** to y, type its, and **Enter** in the field moves. Then **Tab** out of the fields, to **Move**, as the app's own keys are typed in a field rather than acted on; then `c`, and **Shift+↓** to Gallery.

**Shows:** the stage moves, and the blob double-clicked comes to the image's middle, within 2 % of the image's width, 32 pixels, though the camera is turned and mirrored against the stage. The position under the image follows. `c` takes a capture, as **Capture** does: the Capture part says `Captured`, and `<name> is kept in the Gallery.`, its name `Capture` and the time it was taken, in UTC. In the Gallery, the capture's card is first, its Size `1600 × 1200 px` and its Position where the stage stood.

## 3. Autofocus and the stacks

**By pointer:** on Control, in **Move to**, click **Fill in where it is**, add 50 to z, and click **Move**: the image blurs. Then press `a`, or click **Autofocus** in the Focus part. Then the stacks, which the app has no control for yet: click **About**, then **The service’s API (opens in a new tab)**, which opens Swagger UI. Open `POST /api/v1/z_stack/run`, click **Try it out**, put `{"settings":{"name":"Checkpoint C z-stack"}}` in its body, and click **Execute**. The same for `POST /api/v1/smart_stack/run`, with `{"settings":{"name":"Checkpoint C smart stack"}}`. Then **Gallery**.

**By keyboard:** **Tab** to **Fill in where it is**, **Enter**, **Shift+Tab** back to z, type its value with 50 added, **Enter**; **Tab** out of the field, then `a`. The stacks from the second PowerShell window:

```powershell
Invoke-RestMethod -Method Post -Uri http://localhost:5000/api/v1/z_stack/run -ContentType application/json -Body '{"settings":{"name":"Checkpoint C z-stack"}}'
```

```powershell
Invoke-RestMethod -Method Post -Uri http://localhost:5000/api/v1/smart_stack/run -ContentType application/json -Body '{"settings":{"name":"Checkpoint C smart stack"}}'
```

Then **Shift+↓** to Gallery.

**Shows:** while it focuses, **Autofocus** is **Stop**. Then the Focus part says `In focus`, and how far it moved, `µm from where it started.`; the image is sharp again, the stage within half the simulator's depth of field, about 4 µm, of its focus. Each stack's run answers `201` with its invocation, and the Gallery shows each, by its name, `Checkpoint C z-stack` and `Checkpoint C smart stack`, each a **Z-stack**: the basic one's 9 planes 2 µm apart about where it stood, and the smart one's 1 plane, the one it found sharpest, as its settings keep one by default.

## 4. Settings

Each calibration again, on its own, from its part of Settings. Each that changes a device's settings asks first, and is applied with your word.

**By pointer:**

1. **Settings › Simulation:** choose **Clear glass** in **Sample**.
2. **Settings › Camera:** in **Calibration**, click **Run the camera’s calibration**, and **Run the camera’s calibration** in its dialog; then, each in its part, **Take a flat**, **Take a white balance** and **Measure the background**, each with its dialog's button; then **Take darks**: its dialog says the light is switched off for them, and on again after.
3. **Settings › Simulation:** choose **Colour chart**. On **Control**, the chart's middle, where its four middle patches meet, is in the image's upper right, about seven tenths of the way across and three tenths of the way down, where step 2's double-click moved it; with the stage at its zero it is at the image's top edge. Its patches are 150 µm squares, each wider than a third of the view, so only two or three of the gaps between them show: double-click where four patches meet there, to bring the chart's middle to the image's middle. Then **Settings › Camera**, **Fit a colour matrix**, and the same in its dialog. The dialog says that on the simulator the chart's middle is at the stage's (0, 0): it is at the stage's own zero, but the wizard set the zero at the middle of the range, so it isn't at (0, 0) now ([P3.11's notes](../notes/P3.11.md#left)).
4. **Settings › Simulation:** choose **Blobs**.
5. **Settings › Stage:** **Measure the range of motion**, and the same in its dialog; then **Recentre**, the same in its dialog, and **Set the zero** in **Set the zero here?**; then **Measure the backlash**, and the same in its dialog; then **Apply it**, and **Apply it** in **Compensate for the backlash?**.
6. **Settings › Camera–stage mapping:** **Calibrate**, and **Calibrate** in its dialog, which asks for a sample with plenty of detail under the objective.
7. **Settings › Calibration:** **Calibrate…**. The wizard opens as **Calibrate the microscope**, with every task again, in order. Take its first, the z direction, then **Next** past the rest, each calibrated, or take them all; then **Finish**.

**By keyboard:** as by pointer: **Tab** to each button, **Enter**; the sample chosen in **Sample** by **Enter**, the arrows, then **Enter**. The chart is brought to the middle on Control by the arrow keys, then by **Move to**, as in step 2.

**Shows:**

- **The camera:** `The camera is calibrated`, `The flat is taken`, `The white balance is taken`, `The background is measured` and `The darks are taken`, each in its part, and the light on again after the darks. The flat on clear glass takes the slide's dust out of it, as it is taken in two places and the dust moves with the slide.
- **The colour matrix** is fitted on the chart's patches: `The colour matrix is fitted`, the fit within a fraction of a ΔE.
- **The stage:** `The range of motion is measured`, the travel the wizard found, within a few µm, its ends now either side of the zero, x from −598 to 598 µm; `The stage is recentred` and `The zero is set`; `The backlash is measured`, `Turning back, x loses 4.0 µm, 13 steps; y loses 2.0 µm, 6 steps`, then `The backlash is compensated`, the stage compensating by 13 steps in x and 6 in y.
- **The mapping:** `The camera–stage mapping is calibrated`, and nearer the simulator's 0.2429 µm a pixel than the wizard was, with every move kept, as the backlash is compensated now: on the hand run, 0.2429 µm from 40 of 40 moves, where the wizard's was 0.2440 µm from 37.
- **The wizard,** from Settings, lists every task, `every calibration again, in order:`. On the z direction it says `its carriage went up by 100 µm.`, as the z is inverted now: answer **Up**.
- **The live view** is still even and white on the empty slide, with one exception. The flat leaves out the slide's dust, which moves between its two places, but where the shadows of a speck at each place overlap in the image, both frames are dark there, and the flat keeps that part dark. The empty view then shows a brighter spot there: the hand run's showed one, a cell 15.5 % off its mean. Take the flat again with the stage elsewhere, as in item 2, and the spot goes ([P3.11's notes](../notes/P3.11.md#checkpoint-c)).

## Again by keyboard

**Ctrl+C** in the server's window, then from nothing again, the conditions copied again, the server started again, and the app opened again in a new private window:

```powershell
Remove-Item -Recurse -Force target\checkpoint-c
```

Then [step 1](#1-calibrated-from-the-wizard)'s three commands, and steps 1 to 4 by keyboard. Then **Ctrl+C** in the server's window.

## 5. On grblHAL's simulator

The simulated camera imaging through grblHAL's simulated stage: the mapping and the backlash measured, and a double-click moving there. The simulator runs in a third PowerShell window, opened in the checkout, in a folder of its own, as it writes its settings' file where it runs, on a TCP port of the manual checks', 5009, as in Checkpoint B's step 3:

```powershell
New-Item -ItemType Directory -Force target\grblhal-simulated\simulator | Out-Null; Set-Location target\grblhal-simulated\simulator
```

```powershell
D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe -p 5009
```

In the first window, the stage's settings naming the simulator's port, then the server with [configs/grblhal-simulated.toml](../../configs/grblhal-simulated.toml):

```powershell
New-Item -ItemType Directory -Force target\grblhal-simulated\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\grblhal-simulated\settings\device.grbl.json '{"version":1,"values":{"host":"127.0.0.1","port":5009}}'
```

```powershell
cargo run -p tetera-server -- --config configs/grblhal-simulated.toml
```

Open `http://localhost:5000/#/control`. The wizard opens by itself, as nothing is calibrated in this configuration's folder: press **Escape**, and **Close the wizard** in **Close the calibration wizard?**. The simulator as built starts at x, y and z 0, at the end of its travel, which runs from there towards minus: first move a millimetre into it, x and y `-1000` in **Move to**.

The backlash's first probe move is 2 µm, half of one of the simulator's steps of 4 µm, so the probe would see the stage not move, either way, and the backlash would be refused, `Couldn’t measure the backlash`. The app has no field for it: set it to two steps, 8 µm, by a request, in a second window, before measuring:

```powershell
Invoke-RestMethod -Method Put -Uri http://localhost:5000/api/v1/backlash/probe_um -ContentType 'application/json' -Body '8'
```

**By pointer:** **Settings › Camera–stage mapping**, **Calibrate**, and **Calibrate** in its dialog. Then **Settings › Stage**, **Measure the backlash**, and **Measure the backlash** in its dialog. Then **Control**, and double-click on a blob a fifth of the way across and a quarter of the way down.

**By keyboard:** as by pointer, by **Tab** and **Enter**, and the point brought to the middle by **Move to**, as in step 2.

**Shows:** `The camera–stage mapping is calibrated`, its pixel within 2 % of the simulated camera's, 0.24 µm, as this configuration sets none of Checkpoint C's conditions; `The backlash is measured`, 0 steps in x and in y, as grblHAL's simulator has no play, though it says `-0.0 µm` for each; and the blob double-clicked comes to the image's middle, within 2 % of the image's width. Then **Ctrl+C** in the server's window, and in the simulator's.

## 6. The camera's own calibration on the Alvium

**With the owner's word,** as the camera streams. The Alvium 1800 U-507m on USB, with [configs/allied-vision-alvium.toml](../../configs/allied-vision-alvium.toml) and the simulated stage, which moves nothing the camera sees. The camera's settings name the Alvium by its Vimba X ID, as Checkpoint B's step 2 writes them (its [listing](checkpoint-b.md#the-devices-listed) gives the ID, `DEV_1AB22C00CBC8` on this laptop):

```powershell
New-Item -ItemType Directory -Force target\allied-vision-alvium\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\allied-vision-alvium\settings\device.vimba.json '{"version":1,"values":{"serial":"DEV_1AB22C00CBC8","transport_layers":""}}'
```

```powershell
cargo run -p tetera-server -- --config configs/allied-vision-alvium.toml
```

**Its view empty and lit:** the camera pointed at an even, lit, empty view, such as a sheet of white paper filling it, or the microscope's empty slide in its light, with nothing in focus.

**By pointer:** open `http://localhost:5000/#/settings/camera`. In **Calibration**, click **Run the camera’s calibration**, and **Run the camera’s calibration** in its dialog. Then **Take darks**: its dialog says `Cover the camera, or keep any light from it, while they are taken.`, as this microscope has no light the server switches. Cover the camera, its cap on, and click **Take darks** in the dialog. Once `The darks are taken`, uncover it, and click **View**.

**By keyboard:** as by pointer, by **Tab** and **Enter**.

**Shows:** `The camera is calibrated`: its exposure set, the bright end of its image short of full scale, and its flat taken; its white balance `skipped: the camera is monochrome`. Then `The darks are taken`, at its exposure. Uncovered, the live view is even: the camera's own unevenness, its lens's vignetting and the light's, is taken out by its flat, and any dust on its window with it. Then **Ctrl+C** in the server's window.

## 7. On the stage

Steps 1 to 4 again, on the instrument, once its stage is connected, with the owner's word (plan R5, Q2). This step waits for the stage, and doesn't hold up M3's close.

## The end-to-end tests

Steps 1 to 4 as end-to-end tests, each run on a server of its own, on a port the system picks, with its data in the temp folder, the conditions seeded into its settings: once by pointer, in the light theme, and once by keyboard alone, in the dark, with the wizard's findings' look in each and axe on each tab and dialog on the way. They run in the gates' `npm run e2e`, one at a time, in the Playwright project `simulator`, and take about 9 minutes each on the laptop alone:

```powershell
Set-Location web
```

```powershell
npx playwright test e2e/checkpoint-c/pointer.spec.ts e2e/checkpoint-c/keyboard.spec.ts --project simulator --reporter=list
```

**Shows** `2 passed`, and for each, the live view as it was judged, in its annotations: how far the frame's most uneven part is from its mean, and its red, green and blue.

Step 5 on grblHAL's simulator, which the test starts as built on a port the system picks, and step 6 on the Alvium, with the owner's word, its view lit and the person at it to cover it when the test's output says, each alone:

```powershell
$env:TETERA_GRBL_SIM = '1'; npx playwright test e2e/checkpoint-c/grbl.spec.ts --project simulator --reporter=list; Remove-Item Env:TETERA_GRBL_SIM
```

```powershell
$env:TETERA_VIMBA_CAMERA = 'DEV_1AB22C00CBC8'; npx playwright test e2e/checkpoint-c/alvium.spec.ts --project simulator --reporter=list; Remove-Item Env:TETERA_VIMBA_CAMERA
```

**Shows** `2 passed` for step 5, by pointer and by keyboard, in about 3 minutes; `1 passed` for step 6, after `Checkpoint C, step 6: cover the camera now.` and `Checkpoint C, step 6: uncover the camera now.` in its output.

## The baseline

Each calibration's time on the simulator, under the same conditions, as the service's record of each run says it: recorded, not asserted, as budgets come with `cargo xtask perf`. On the debug build first, then the release build:

```powershell
$env:TETERA_BASELINE = '1'; npx playwright test e2e/checkpoint-c/baseline.spec.ts --project simulator --reporter=list
```

```powershell
cargo build --release -p tetera-server
```

```powershell
$env:TETERA_SERVER = (Resolve-Path ..\target\release\tetera-server.exe).Path; npx playwright test e2e/checkpoint-c/baseline.spec.ts --project simulator --reporter=list; Remove-Item Env:TETERA_SERVER
```

**Shows** for each build a table of each run and how long it took, then `1 passed`. [P3.11's notes](../notes/P3.11.md#the-baseline) hold the laptop's figures.

Then the debug build's live view of pylon's emulator, which P2.19 measured at 5.5 frames a second, now that P3.00 builds the preview's copy optimised: Checkpoint B's baseline, on that camera alone:

```powershell
$env:TETERA_PYLON = '1'; npx playwright test e2e/checkpoint-b/baseline.spec.ts --workers=1 --reporter=list -g 'Basler'; Remove-Item Env:TETERA_PYLON, Env:TETERA_BASELINE
```

**Shows** the emulator's table, as [Checkpoint B's baseline](checkpoint-b.md#the-baseline) does, then `1 passed`.

```powershell
Set-Location ..
```

## When you're done

Each step's data is in its folder under `target\`: its datasets, its settings, its calibration sets and its log. Remove them as at the start once they are no longer wanted. The private windows keep nothing once closed.
