# Checkpoint D

What M4 delivered, shown on the laptop: slide scans on the simulator, as the OpenFlexure Microscope takes them. A histo scan follows the tissue, takes a smart stack at each field of it and passes the glass by, its mosaic growing as it goes, and stitches itself at its end; the stitched image opens in the Gallery's deep-zoom viewer, seamless and evenly lit. A snake scan is cancelled part way, the stage goes back where it began, and its card stitches what it kept. The scan's ZIP and the stitched image's overview download. A minute's timelapse autofocuses before each frame while the simulator's focus drifts, and its frames step and play in the viewer. Then a snake scan on grblHAL's simulated stage ([phases/m4.md](../phases/m4.md)). The orchestrator runs this script and records what it saw in [notes/P4.10.md](../notes/P4.10.md#checkpoint-d), and the owner runs it later ([plan §6.1](../plan.md#61-milestones-waves-and-phases)).

The script takes the checkpoint's seven steps in order. Steps 1 to 5 each say what to do by pointer, then by keyboard alone, then what it shows. They run on one server, one after another, as one person takes them from tab to tab: take them by pointer, then from nothing again by keyboard ([Again by keyboard](#again-by-keyboard)). Step 6 runs on grblHAL's simulator, and step 7 waits for the instrument. The end-to-end tests in `web/e2e/checkpoint-d/` take steps 1 to 6, by pointer and by keyboard ([The end-to-end tests](#the-end-to-end-tests)). After the seven steps come the tests and the baseline.

**The simulated instrument, calibrated.** The server starts on the simulator with Checkpoint C's conditions ([demos/checkpoint-c.md](checkpoint-c.md)): its camera turned 30° on its mount and mirrored, its light uneven, its image darker towards the corners and cast warm, six specks of dust on its optics and some on the slide, a fixed pattern and hot pixels in its sensor; its stage's z reversed and play in x and y. Two differ: its focus drifts 10 µm a minute, so that a minute's timelapse sees it, and its stage's travel ends 1.5 to 2.5 mm from the middle, so that the scans have room. It is calibrated as Checkpoint C left it: the stage's z direction, range and backlash, the camera's exposure and background, and the camera–stage mapping are the records [configs/checkpoint-d/](../../configs/checkpoint-d/) keeps, copied into the data root before the first start with the conditions. The calibration set, the flat, the white balance and the darks, is images, not records: it is taken first, by the calibration wizard, which opens by itself with that one task ([P4.10's notes](../notes/P4.10.md#the-records) say how the records were taken).

**Autofocus before each scan.** The focus drifts up 10 µm a minute from the server's start, and a scan goes back to where it began, z included: each step that scans or takes a timelapse starts with **Autofocus** on Control. An autofocus searches about 60 µm either side of where the stage is, so it reaches the focus after up to about 5 minutes' drift. After a longer pause, first type in **Move to**'s z 10 µm for each minute since the server started, where the focus has got to, and press **Enter**; then **Autofocus**.

**What it opens.** Steps 1 to 5 open no device: the camera, the stage and the light are the server's own simulators. Step 6 runs grblHAL's simulator, which listens on every interface, so Windows Firewall may ask about it on its first start: the answer is the owner's, and loopback, all step 6 uses, works either way ([grblhal.md](../hardware/grblhal.md#running-it-on-windows)). Every step changes nothing outside the checkout's `target\`.

It takes about an hour, without the time a first build takes: steps 1 to 5 about a quarter of an hour by pointer and as long again by keyboard, as each scan and the timelapse take their time on the simulator ([The baseline](#the-baseline)); step 6 a quarter of an hour.

## Before you start

A PowerShell window, in the checkout, on `main` with M4 merged:

```powershell
Set-Location D:\repos\tetera3
```

```powershell
git status --short --branch
```

**Shows** `## main...origin/main`, and nothing more. Run before P4.10 is merged, in its worktree, it shows its branch, `p/4.10-checkpoint-d`, instead.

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
Remove-Item -Recurse -Force target\checkpoint-d, target\grblhal-simulated -ErrorAction SilentlyContinue
```

A second PowerShell window, in the same folder, for the commands that go beside a running server. Each step starts the server in the first window, where it holds the window until **Ctrl+C** stops it. Before each step's server starts, the one before it must have stopped, as each serves on port 5000:

```powershell
Get-NetTCPConnection -LocalPort 5000 -State Listen -ErrorAction SilentlyContinue
```

**Shows** nothing once the port is free.

**The status indicator reads the host too:** each server checks the data root's disk, the memory and the GPU. While the laptop is short of memory, as it is while other work builds, or of disk, the indicator says **Degraded** or **Fault** for the host alone, and its details name the memory or the disk.

## The instrument, calibrated

The simulated instrument and its calibrations, copied into the data root's settings, then the server with [configs/checkpoint-d.toml](../../configs/checkpoint-d.toml):

```powershell
New-Item -ItemType Directory -Force target\checkpoint-d\settings | Out-Null
```

```powershell
Copy-Item configs\checkpoint-d\*.json target\checkpoint-d\settings\
```

```powershell
cargo run -p tetera-server -- --config configs/checkpoint-d.toml
```

**Shows** the server's log at Info: the stage, the light and the camera made, each a simulator's, then `tetera-server: listening on http://127.0.0.1:5000`.

Open `http://localhost:5000/#/control`. The calibration wizard opens by itself, `Welcome to your microscope`, with one task, **The camera**: `No flat is taken for the camera as it was calibrated.` The records hold every other calibration; the calibration set is taken by the camera's task, on the empty slide, which also sets the exposure again, as the server doesn't as it starts.

**By pointer:**

1. **The wizard:** click **Start**. On `Calibration: the camera`, click **Take the specimen off**, then **Calibrate the camera**, and wait for its summary. Click **Next**, and on `Calibration: what was found`, **Finish**.
2. **Settings › Simulation:** choose **Tissue** in **Sample**, then click **Load sample**.

**By keyboard:** in the wizard, each button by **Tab**, pressed by **Enter**. Then the tabs by **Shift+↓** and **Shift+↑**, from anywhere but a field; Settings' sections by **Tab** to the section's link and **Enter**; **Sample** opened by **Enter**, **Tissue** chosen by the arrows and **Enter**; **Load sample** by **Tab** and **Enter**.

**Shows:**

- **The camera's task:** the empty slide first olive-yellow, darker to the corners, with its specks; then in about 25 s, `Set the exposure to 15.89 ms at a gain of 1, its bright end at 68 % of full scale; measured the white balance, the flat field and the background. Took 1 master dark into calibration set 1, as its version 3; its flat applies.`, with red gained 1.036 and blue 2.253, and the background `0 % of the field by its texture`. It switches the light off for the darks, and on again after. One line of it, on the flat, ends ``run `dark` ``, its backticks shown as typed, as Checkpoint C found.
- **Settings › Calibration:** the z direction, the range and the camera–stage mapping each `Calibrated on Jan 2, 2027,` between 12:01 and 12:03 AM, when the records were taken, and the camera at the wizard's time; `The stage's z is inverted.`, x from −2494 µm to 1498 µm and y from −999 µm to 1999 µm, `A pixel is 0.243 µm on the stage.` and `The image is turned 30.0° against the stage, and mirrored.` Its `The fit is within 0.00 px.` is a slip of its units, noted in [P4.10's notes](../notes/P4.10.md#left).
- **The live image** on Control is the simulator's tissue, pink with dark nuclei, the glass light grey and even.

## 1. A histo scan, stitched

**By pointer:**

1. **Control:** in **Move to**, type x `-498` and y `300`, leave z as it is, and press **Enter**: the scan's start, 200 µm from the middle of the stage's travel, where the tissue has glass within 300 µm. Then click **Autofocus** in the **Focus** part.
2. **Slide Scan:** choose **Histo scan** in **Scan workflow**. Type `300` in **Range** and press **Enter**. Leave **At each field** at **A smart stack** and **Stitch automatically** on. Click **More**, and type `Checkpoint D histo scan` in **Name**.
3. Click **Start the scan**, and watch it to its end.

**By keyboard:** on Control, **Tab** to **Move to**'s x, type `-498`, **Tab** to y, type `300`, and **Enter**; then **Tab** out of the fields, as the app's keys are typed in a field rather than acted on, and `a`. On Slide Scan, **Tab** to **Scan workflow**, **Enter**, the arrows to **Histo scan**, **Enter**; **Tab** to **Range**, type `300`, **Enter**; **Tab** to **More**, **Enter**; **Tab** to **Name** and type it, without **Enter**; **Tab** to **Start the scan**, **Enter**.

**Shows:**

- **Before it starts:** autofocus says `In focus at` a z about 10 µm for each minute since the server started, and how far that is from where it started: about +30 µm after the wizard's three minutes or so. The Slide Scan tab's form shows the histo scan's blurb and its settings: **Overlap**, **Range**, **Equal steps across and down**, **Sample covers more than**, **At each field**, **Planes kept**, **Step** and **Stitch automatically**, and under **More** the rest, **Planes judged**, **Sharpness**, **Take-up**, **Background tolerance** and **Name**.
- **As it scans:** **Scanning**, its workflow and, once its first field's image is stored, its name; **Images taken** counting up, **Time run**, and what it does now, such as `Site 1, at (-498.125, 300) µm: 0 images taken: Attempt 1: plane 1 at 1.7 µm`, as the smart stack climbs through z from below the focus. Its log names each site as it goes, and the one of glass, `glass, passed by`. The live image shows until the mosaic has its first frame; then the mosaic grows, image by image, `2 images drawn`, each tile outlined and numbered while **Outline its tiles** is on.
- **At its end,** in about 25 s on the laptop's graphics card, where the server computes by default, or a minute on the processor, as the end-to-end tests run it: `The scan is done`, `Scanned 6 sites, taking 5 images in 21.2 s, passing 1 site of glass by: the spiral reached its range; stitched.`, and its stitch, `Stitched 5 tiles into 3680 × 2370 pixels, 215 pyramid tiles: 6 pairs used, 1 unsure, 0 missed, in 1.9 s.`, the size a pixel more or less from run to run. **Images taken** 5, **Sites** `6, 1 of them glass`; the mosaic `5 images drawn: the scan has finished`; the log's last lines `The stage is back where the scan began`, with its place, and `The scan was stitched`; and the links **Open the stitched image**, **Open the scan in the Gallery** and **Download its ZIP**. Control's position is back at x −498.1, y 300.0.

## 2. Deep zoom

**By pointer:** on the scan's end, click **Open the stitched image**. The viewer opens, `Checkpoint D histo scan, stitched`, all of it in view. Turn the mouse wheel over the picture, away from you, until it shows its pixels, the scale at the top right past 100 %. Drag the picture left. Click **Show all of it**. Click along **Brightness**'s track, three quarters of the way, then **Reset the looks**. Click **Full screen**, then **Leave full screen**. Then **Close the viewer**.

**By keyboard:** **Tab** to **Open the stitched image**, **Enter**. In the viewer: `+` four times, to its pixels; the arrows, left and up, to pan; `0` for all of it; **Tab** to **Brightness**, **End**; **Tab** to **Reset the looks**, **Enter**; `f` for full screen and `f` again to leave it; then **Escape**.

**Shows:**

- **The stitched image is one seamless picture:** the tissue's edge and the glass run across where the tiles meet without a line or a step. The glass is light grey, with no cast, and evenly lit across each tile, with no darker corners, and no dark speck repeats at the same place in each tile, as the optics' dust would: the stitch took the vignette, the light's unevenness and the dust out through the flat. The few soft grey blobs on the glass are the slide's own dust, out of focus, which is on the specimen and moves with it. The end-to-end test measures it, each tile within 2.5 % of even and the tiles within 1 % of each other, and each tile within a pixel of where the simulator's truth puts it ([The end-to-end tests](#the-end-to-end-tests)).
- **Zoomed in,** the scale goes from about a quarter to past 100 %, 26 % to 129 % in 35 turns of the wheel in a window 1,024 pixels wide, and the picture sharpens as the pyramid's finer tiles come: nuclei, red cells in a vessel, the fibres' texture. The navigator at the corner shows the part in view, which moves as the picture is panned.
- **The looks:** the picture brightens with **Brightness**, 159 % three quarters along its track, and **Reset the looks** puts each back at 100 %.
- **Full screen** fills the screen with the picture; tooltips and dialogs don't show there. A browser may refuse it, as the Claude app's own browser pane does: then the button does nothing, and the viewer stays as it was ([P4.10's notes](../notes/P4.10.md#left)).

## 3. A snake cancelled, then stitched from its card

**By pointer:**

1. **Control:** click **Autofocus**.
2. **Slide Scan:** choose **Snake scan** in **Scan workflow**. Type `4` in **Columns** and `3` in **Rows**. Under **More**, type `Checkpoint D snake` in **Name**. Click **Start the scan**.
3. Once **Images taken** reads `2 of 12`, click **Cancel**.
4. **Gallery:** on the card `Checkpoint D snake`, click **Stitch**.

**By keyboard:** `a` on Control, out of any field. On Slide Scan, the workflow chosen as in step 1, **Columns** and **Rows** reached by **Tab** and typed, **Enter** after each; the name as in step 1; **Start the scan** by **Tab** and **Enter**; then **Tab** to **Cancel**, **Enter**. **Shift+↓** to Gallery, **Tab** to the card's **Stitch**, **Enter**.

**Shows:**

- **As it cancels:** `Cancelling: the scan keeps what it took, and the stage goes back…`, then **Scan ended**, `The scan was cancelled`: `It kept 2 images, from 2 sites, in` its time, `The stage went back to where the scan began.`; or 3 images, from 3 sites, where the third field's image was stored before **Cancel** came, as in the phase's run. The log says so too, `The stage is back where the scan began`, with its place. Control's position is where the snake began. In the Gallery, its card begins `Incomplete (was cancelled:`, where it was and why, and ends with its frames, `2 of 12 frames.` or `3 of 12 frames.`
- **Its card's Stitch:** `Stitch: running`, then `Stitch: done`, `For Checkpoint D snake.` and, for two fields, `Stitched 2 tiles into 2640 × 1200 pixels, 90 pyramid tiles: 1 pairs used, 0 unsure, 0 missed, in 1.5 s.`, or for three, `Stitched 3 tiles into 3680 × 1201 pixels, 118 pyramid tiles: 2 pairs used, 0 unsure, 0 missed, in 1.1 s.`; and a new card first in the Gallery, `Checkpoint D snake, stitched`, a **Stitched image**.

## 4. Downloads

**By pointer:** in the Gallery, on the card `Checkpoint D histo scan`, click **Everything (ZIP)**. On the card `Checkpoint D histo scan, stitched`, click **Overview (JPEG)**. Open each from the browser's downloads.

**By keyboard:** **Tab** to each link, **Enter**.

**Shows:** the ZIP, about 21 MB, holding `metadata.json` and a `README.txt`; `frames\`, one `.raw` of 3,840,000 bytes for each of the scan's five images; and `artifacts\`, each frame's preview, the thumbnail, the scan's record `scan.json` and its log `scan.log`. The overview, a JPEG of 1840 × 1185 pixels, the stitched image at half its size: the largest level of its pyramid no side of which is over 2,048 pixels.

## 5. A timelapse

**By pointer:**

1. **Control:** click **Autofocus**.
2. **Sequence:** type `10` in **Interval**; in **Duration**, `1` in **Minutes** and `0` in **Seconds**; switch **Autofocus before each frame** on, and leave **Autofocus range** at `120`; type `Checkpoint D timelapse` in **Name**. Click **Start the sequence**, and watch it to its end.
3. Click **Open it in the Gallery**. In the viewer, click along **Frame**'s track at each frame in turn, from the second to the right end, then at its left end. Type `2` in **Each for**, click **Play the frames**, and watch it to the last frame, where it stops.

**By keyboard:** `a` on Control; on Sequence, each field by **Tab**, typed, **Enter**; the switch by **Tab** and **Enter**; the name without **Enter**; **Start the sequence** by **Tab** and **Enter**. At its end, **Tab** to **Open it in the Gallery**, **Enter**; in the viewer, `.` for each next frame, to the last; **Tab** to **Frame**, **Home**; **Tab** to **Each for**, type `2`, **Enter**; then **Shift+Tab** twice, back to **Play the frames**, which comes before it, **Enter**, and watch it to the last.

**Shows:**

- **Its plan,** before it starts: `7 frames, one every 10 s for 1 min 00 s.`
- **As it runs:** `Point 0: focusing`, then each point's frame; **Points taken** counting up of 7, **Points skipped**, **Time run** and **Time left**; the latest frame beside it, in focus each time, though the simulator's focus drifts 10 µm in the minute, past the depth of field, about 8 µm. Its log says when each point was taken and where it focused, each about 1.7 µm higher than the last, such as `Point 1 taken 4.8 s after its time, focused at z =` and its z: each frame comes after its autofocus, about 5 s.
- **At its end,** after about 65 s: `The sequence is done`, and on the graphics card, where the server computes by default, all seven points taken, `Took 7 frames of its 7 points in 1 min 05 s, skipping none.`, with **Points taken** `7 of 7` and **Points skipped** `0`. Fewer frames means the laptop was busy, or the server computes on the processor, where each point's autofocus and frame take 13 to 35 s and three or four are taken: a point whose whole interval passed while the work before it ran is skipped, never caught up ([ADR-0050](../adr/0050-sequences.md)), and its log says so as it happens, as `Skipped point 2: its interval passed while the work before it ran`. **Points skipped** counts them, the end names them, as `skipping point 2`, and the points taken and skipped make 7. Its card in the Gallery: **Frames** `7 of 7`, or as many as were taken, and **Exposure** `15.89 ms`.
- **In the viewer:** `Frame 1 of 7, at 0:00:04.8`, each frame's time from the sequence's start, the first after its autofocus; `Frame 7 of 7, at 0:01:04.9` at the slider's right end; played, the frames follow each other every 2 s to the last, where the playing stops. Each frame shows as the camera took it, the glass olive and its corners darker, as a scan's frames show in the Gallery: the live image and the stitched image are developed through the calibration set, and a frame's preview isn't ([P4.10's notes](../notes/P4.10.md#left)).

## Again by keyboard

**Ctrl+C** in the server's window, then from nothing again, the instrument copied again, the server started again:

```powershell
Remove-Item -Recurse -Force target\checkpoint-d
```

Then [The instrument, calibrated](#the-instrument-calibrated)'s three commands, its wizard and its sample, and steps 1 to 5 by keyboard. The server's start begins the focus's drift again from nothing. Then **Ctrl+C** in the server's window.

## 6. On grblHAL's simulator

The simulated camera imaging through grblHAL's simulated stage: a snake scan, stitched and viewed in deep zoom. The simulator runs in a third PowerShell window, opened in the checkout, in a folder of its own, as it writes its settings' file where it runs, on a TCP port of the manual checks', 5009, as in Checkpoint C's step 5:

```powershell
New-Item -ItemType Directory -Force target\grblhal-simulated\simulator | Out-Null; Set-Location target\grblhal-simulated\simulator
```

```powershell
D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe -p 5009
```

In the first window, the stage's settings naming the simulator's port, and the camera's putting its focus a millimetre into the simulator's z travel, which ends at 0, where the simulated camera's focus is unless its settings say otherwise, so an autofocus there would search past the travel's end; then the server with [configs/grblhal-simulated.toml](../../configs/grblhal-simulated.toml):

```powershell
New-Item -ItemType Directory -Force target\grblhal-simulated\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\grblhal-simulated\settings\device.grbl.json '{"version":1,"values":{"host":"127.0.0.1","port":5009}}'
```

```powershell
Set-Content -Encoding ascii target\grblhal-simulated\settings\device.sim-camera.json '{"version":1,"values":{"focus_z_um":-1000}}'
```

```powershell
cargo run -p tetera-server -- --config configs/grblhal-simulated.toml
```

Open `http://localhost:5000/#/control`. The wizard opens by itself, as nothing is calibrated in this configuration's folder: press **Escape**, and **Close the wizard** in **Close the calibration wizard?**. The simulator as built starts at x, y and z 0, at the end of its travel, which runs from there towards minus: first move a millimetre into it, x, y and z `-1000` in **Move to**, where the camera's focus now is. The slide keeps the simulated camera's own specimen, its blobs, on which Checkpoint C's step 5 measured the mapping: on the tissue there the mapping follows too few of its moves to fit.

**By pointer:** **Control**, **Autofocus**. **Settings › Camera–stage mapping**, **Calibrate**, and **Calibrate** in its dialog. Then **Slide Scan**: **Snake scan**, **Columns** `2` and **Rows** `2`, under **More** the name `Checkpoint D on grblHAL`, and **Start the scan**. At its end, **Open the stitched image**, and the wheel over the picture, to its pixels.

**By keyboard:** as by pointer, by **Tab** and **Enter**, `a` for autofocus, and `+` in the viewer.

**Shows:** `In focus`, after the progress beside **Autofocus** says that too few frames came and it is `stepping instead`, as the simulator moves no slower than about 120 µm/s, and counts the fine pass's steps, `Fine steps: 1 of 25` to `25 of 25`, each with its z, and the coarse pass's 31 before them where its sweep saw too few as well; `The camera–stage mapping is calibrated`, its pixel within 2 % of the simulated camera's, 0.24 µm, as this configuration sets none of Checkpoint C's conditions; the scan's end, `Scanned 4 sites, taking 4 images in` its time, `every site was visited; stitched.`, and `Stitched 4 tiles into` its size; the stitched image in the viewer, the blobs running across where the tiles meet, sharpening as it zooms. Then **Ctrl+C** in the server's window, and in the simulator's.

## 7. On the instrument

Steps 1 to 5 again, on the instrument, once its stage is connected, with the owner's word (plan R5, Q2). This step waits for the stage, and doesn't hold up M4's close.

## The end-to-end tests

Steps 1 to 5 as end-to-end tests, each run on a server of its own, on a port the system picks, with its data in the temp folder, the instrument seeded into its settings and its calibration set taken through the server as it starts: once by pointer, in the light theme, and once by keyboard alone, in the dark, with axe on each tab and the viewer on the way. They run in the gates' `npm run e2e`, one at a time, in the Playwright project `simulator`, and take about 4 minutes each on the laptop alone:

```powershell
Set-Location web
```

```powershell
npx playwright test e2e/checkpoint-d/pointer.spec.ts e2e/checkpoint-d/keyboard.spec.ts --project simulator --reporter=list
```

**Shows** `2 passed`, and for each, in its annotations: the scan's sites, images and glass; each tile's distance from where the truth puts it; the empty slide's light and each tile's, through the optics' light and without it; the snake's kept fields and its stitch; the ZIP's frames and the overview's size; and each timelapse frame's distance from the focus as it was taken.

Step 6 on grblHAL's simulator, which the test starts as built on a port the system picks, alone:

```powershell
$env:TETERA_GRBL_SIM = '1'; npx playwright test e2e/checkpoint-d/grbl.spec.ts --project simulator --reporter=list; Remove-Item Env:TETERA_GRBL_SIM
```

**Shows** `2 passed`, by pointer and by keyboard, in about 5 minutes, and in each test's annotations how far from the focus the autofocus stopped, its line in the log, which says the fine pass stepped, as the simulator moves no slower than about 120 µm/s, how far each of the scan's fields was, and each tile's distance from where the truth puts it.

## The baseline

Each step's time on the simulator, under the same conditions, as the service's record of each run says it, and each stitch's: recorded, not asserted, as budgets come with `cargo xtask perf`. Its server computes on the graphics card, as the server does by default, and says so; with `$env:TETERA_FORCE_CPU = '1'` set first, on the processor, as the end-to-end tests run it. On the debug build first, then the release build, which takes a while to build the first time:

```powershell
$env:TETERA_BASELINE = '1'; npx playwright test e2e/checkpoint-d/baseline.spec.ts --project simulator --reporter=list
```

```powershell
cargo build --release -p tetera-server
```

```powershell
$env:TETERA_SERVER = (Resolve-Path ..\target\release\tetera-server.exe).Path; npx playwright test e2e/checkpoint-d/baseline.spec.ts --project simulator --reporter=list; Remove-Item Env:TETERA_SERVER, Env:TETERA_BASELINE
```

**Shows** for each build a table of each run and how long it took, and what each said of itself, then `1 passed`, in about 3 minutes. [P4.10's notes](../notes/P4.10.md#the-baseline) hold the laptop's figures.

```powershell
Set-Location ..
```

## When you're done

Each step's data is in its folder under `target\`: its datasets, its settings, its calibration sets and its log. Remove them as at the start once they are no longer wanted.
