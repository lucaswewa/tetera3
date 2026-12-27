# Checkpoint A

What M1 delivered, shown on the laptop: the virtual microscope. It has the OpenFlexure Microscope's View, Control, Gallery, Settings, Logging and About tabs, on the simulated camera and stage, with every device, node and workflow plugged in through `tetera-ext-api` ([phases/m1.md](../phases/m1.md)). The orchestrator runs this script and records what it saw in [notes/P1.30.md](../notes/P1.30.md#checkpoint-a), and the owner runs it later ([plan §6.1](../plan.md#61-milestones-waves-and-phases)).

The script takes the checkpoint's six steps twice: first by pointer, following each step's **By pointer**, then from nothing again by keyboard alone, following its **By keyboard** ([Between the passes](#between-the-passes)). Each step says what to do each way, then what it shows. The end-to-end tests in `web/e2e/checkpoint-a/` take the same steps, `pointer.spec.ts` and `keyboard.spec.ts`. After the six steps come three runs of their own: the Fault level, the baseline and the soak.

The whole script takes about an hour, half of it the soak, and longer if the server builds from nothing. It opens no real device: the stage and the camera are the simulators.

## Before you start

A PowerShell window, in the checkout, on `main` with M1 merged:

```powershell
Set-Location D:\repos\tetera3
```

```powershell
git status --short --branch
```

**Shows** `## main...origin/main`, and nothing more. Run before P1.30 is merged, in its worktree, it shows its branch, `p/1.30-checkpoint-a`, instead.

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

**Shows** how many packages it added, and `found 0 vulnerabilities`.

```powershell
npm run build
```

**Shows** Vite's list of what it wrote to `dist\`, ending `✓ built in` and a time.

```powershell
Set-Location ..
```

**The server,** `tetera-server-samples`: the server with the sample extensions, which step 6 needs, and the checkpoint's configuration, [configs/checkpoint-a.toml](../../configs/checkpoint-a.toml). That configuration keeps the server's data, settings and log in `target\checkpoint-a`, away from `C:\ProgramData\Tetera`. Remove the folder that an earlier run left, so that this run starts from nothing:

```powershell
Remove-Item -Recurse -Force target\checkpoint-a -ErrorAction SilentlyContinue
```

```powershell
cargo run -p tetera-server --features samples --bin tetera-server-samples -- --config configs/checkpoint-a.toml
```

**Shows,** once it has built, the server's log at Info: the compute backend, CUDA on the laptop's NVIDIA; the simulator drawing on the GPU; the stage and the camera made; the extensions installed, `extensions=7 devices=2 nodes=11 workflows=2`; and the app served at `/`. Then:

```text
tetera-server: listening on http://127.0.0.1:5000
```

The server holds the window while it runs. The first build takes some minutes; later ones take seconds. Without `--bin`, cargo would build the plain `tetera-server.exe` with the samples too, and the app's other end-to-end tests want it without them. In a second PowerShell window:

```powershell
Start-Process http://127.0.0.1:5000/
```

**Shows** the app in the default browser, on View. Leave the server running until the Fault level is done.

## 1. View

**By pointer and by keyboard:** nothing to do: the app opens on View.

**Shows** View chosen in the rail at the left, and the simulated specimen live: round blobs, red, purple and grey, on an olive field of light, drawn afresh fifteen times a second. The frame rate shows in the image's lower left corner, `15 fps` or near it. The status indicator at the foot of the rail says **Healthy**.

## 2. Control

**By pointer:**

1. Click **Control** in the rail.
2. Click the D-pad's right arrow, **Move right**.
3. Click its left arrow, **Move left**.
4. Turn the mouse wheel a notch away from you over the image.

**By keyboard:** the keys work anywhere on the tab, but not in a field. **?** lists them, and the rail's.

1. Press **Shift+↓** to go to Control.
2. Press **→**, then **←**.
3. Press **Tab** until the D-pad's **Move down** has the focus, then **Enter**. Press **↑**.
4. Press **Page Up**.

**Shows** the Stage panel's line, `x 0.0 y 0.0 z 0.0 µm`, and the live image beside it.

- **Move right**, or **→**, moves the stage 100 µm: the line says `x 100.0`, and the image shows the field 100 µm along.
- **Move left**, or **←**, brings it back to `x 0.0` and to the field it showed before.
- **Move down** with **Enter** goes to `y 100.0`, and **↑** comes back to `y 0.0`.
- **The wheel,** or **Page Up**, focuses up 5 µm: `z 5.0`, and the blobs soften a little.
- A key or a button held down keeps the stage moving until it is let go.

## 3. A capture in the Gallery

**By pointer:**

1. Click **Capture**, under the image.
2. Click **Gallery** in the rail.
3. Click the capture's picture, at the top of its card. Close the viewer with **Close the viewer**.
4. Click **Picture (JPEG)** on the card.

**By keyboard:**

1. Press **Tab** until **Capture** has the focus, then **Enter**.
2. Press **Shift+↓** three times, to Gallery.
3. Press **Tab** until the capture's picture has the focus, then **Enter**. Press **Escape** to close the viewer.
4. Press **Tab** until **Picture (JPEG)** has the focus, then **Enter**.

**Shows:**

- **The capture:** a notice, **Captured**, that says `Capture <date> <time> UTC is kept in the Gallery.`, with the link **Picture (JPEG)**.
- **Its card,** first in the Gallery: the capture's name, the word Capture, Size `1600 × 1200 px`, Position `(0.0, 0.0, 5.0) µm`, Exposure `10 ms`, Gain `1×`, and when it was taken. Under them, **Picture (JPEG)**; and under **More downloads**, the raw frame, everything as a ZIP, and the metadata.
- **The viewer:** the capture, fitted to the window, its zoom shown, with Zoom out, Zoom in, Show all of it, and Close the viewer. Closed, it gives the focus back to the picture.
- **Picture (JPEG):** the browser downloads the capture's picture, `preview.jpg`.

## 4. Settings

**By pointer:**

1. Click **Settings** in the rail. Display opens. In **Theme**, choose **Dark**.
2. Click **Camera** in the sections' list. In **Exposure**, type `20` and press **Enter**.
3. Click **Simulation**. In **Sample**, choose **Tissue**.
4. Click **A picture to lay on the slide**, and choose `C:\Windows\Web\Wallpaper\Windows\img0.jpg`. Click **Lay it on the slide**.
5. Click **Remove sample**, then **Load sample**.
6. Click **Camera**. It opens where Simulation was scrolled to, so scroll up to its top, to its small live image.

**By keyboard:**

1. Press **Shift+↓** twice, to Settings. Press **Tab** until **Theme** has the focus. Press **Enter**, **↓** until **Dark**, then **Enter**.
2. Press **Shift+Tab** until **Simulation**, in the sections' list, has the focus, then **Enter**.
3. Press **Tab** until **Sample** has the focus. Press **Enter**, **↓** until **Tissue**, then **Enter**.
4. Press **Shift+Tab** until **A picture to lay on the slide** has the focus, then **Enter**, and choose the picture in the dialog. Press **Tab** until **Lay it on the slide**, then **Enter**.
5. Press **Tab** until **Remove sample**, then **Enter**; then to **Load sample**, and **Enter**.
6. Press **Shift+Tab** until **Camera**, in the sections' list, has the focus, then **Enter**. Press **Tab** until **Exposure**, then **Ctrl+A**, type `20` and press **Enter**.

**Shows:**

- **Theme** offers **As the computer is**, **Light** and **Dark**. **Dark** turns the whole app dark at once, and the switch at the foot of the rail now offers the light theme. It stays so the next time this browser opens the app: the theme is this browser's own.
- **Exposure:** `20`, kept by the microscope: the camera's next frames are exposed for 20 ms.
- **Tissue:** its own settings show, Nuclei, Haematoxylin and Eosin, and the slide holds stained tissue in place of the blobs: pink, with dark nuclei, a vessel of red cells, and fat cells.
- **The picture:** a notice, **Laid on the slide**, says `img0.jpg, 3840 × 2400 pixels.` The sample is now **Picture**, laid out **Repeated across the slide**.
- **Remove sample:** the slide comes off the stage, and the button becomes **Load sample**, which puts it back.
- **Camera's live image,** small at the top of its section: part of the wallpaper, its blue and green ribbons, live.

## 5. Logging and About

**By pointer:** click **Logging** in the rail, then the group **capture.run**. Then click **About**.

**By keyboard:** press **Shift+Tab** to leave the Exposure field, whose keys are its own, then **Shift+↓** to Logging. Press **Tab** until the group **capture.run** has the focus, then **Enter**. Then **Shift+↓** to About.

**Shows:**

- **Logging:** the server's records at Info and above, in groups by what made them, the newest group first, with a link to this run's log file. **capture.run** opens on the capture's seven records: `capture` queued as a job, its start, `0%, 0 of 1: Capturing`, `it made dataset` and the dataset's ID, `100%, 1 of 1: Making its preview`, and the two artifacts it attached. The group **tetera_api_sim::thing** says `a picture of 3840 × 2400 pixels lies on the simulated slide`.
- **About:** Tetera's version, `0.1.0`, and the extension API's, `1.0.0` (`1.0.0-alpha.2` before P2.23); the simulated stage and camera, each Healthy; the graphics cards, on the laptop Intel's Iris Xe and the NVIDIA GeForce RTX 3070 Ti Laptop GPU; and what it computes on, `CUDA, on the graphics card`, with why.

## 6. A sample extension's workflow

The spiral scan is P1.29's sample extension, written only against `tetera-ext-api`. `tetera-server-samples` installs it, and serves its workflow as the Thing `spiral_scan`.

**By pointer:**

1. On About, click **The service's API (opens in a new tab)**. Swagger UI opens on the API.
2. Open `http://127.0.0.1:5000/docs#/default/start_action_api_v1_spiral_scan_run_post` in a new tab: **Ctrl+T**, paste it, **Enter**. The operation `POST /api/v1/spiral_scan/run` opens. Swagger UI opens the operation an address names only as the page loads, so changing the address of the tab already on the API doesn't.
3. Click **Try it out**. Replace the request body with this, then click **Execute**:

   ```json
   { "settings": { "frames": 3 }, "title": "Checkpoint A" }
   ```

4. Back in the app's tab, click **Gallery**. Click the scan's picture, then **Play the frames**. Close the viewer.
5. Click **Everything (ZIP)** on the scan's card.

**By keyboard:**

1. In the second PowerShell window:

   ```powershell
   Invoke-RestMethod -Method Post http://127.0.0.1:5000/api/v1/spiral_scan/run -ContentType application/json -Body '{"settings":{"frames":3},"title":"Checkpoint A"}'
   ```

2. In the app, press **Shift+↑** four times, from About to Gallery.
3. Press **Tab** until the scan's picture has the focus, then **Enter**. Press **.** for the next frame, then **Escape**.
4. Press **Tab** until **Everything (ZIP)** has the focus, then **Enter**.

**Shows:**

- **The run:** a 201 response, the invocation, `pending`, with its ID, its links and the input as given. PowerShell prints it as a list.
- **The scan's card,** first in the Gallery: `Spiral scan <date> <time> UTC`, the words Spiral scan, Frames `3 of 3`, Size `1600 × 1200 px`, Centre `(0.0, 0.0, 5.0) µm`, when it was taken, and its Duration, under a second. The title, `Checkpoint A`, names the job, not the card.
- **The viewer:** `Frame 1 of 3`, of the picture on the slide. **Play the frames** steps through them to `Frame 3 of 3`, half a second each, and stops; **.** steps one frame.
- **Everything (ZIP):** the browser downloads the scan's dataset, about 11 MB, as `Spiral scan <date> <time> UTC.zip`, the colons in its time made underscores.
- **Logging,** looked at again, has the run in a group of its own, **spiral_scan.run**: its job queued under the title `Checkpoint A`, then its progress frame by frame.
- **The stage** is back where the scan began, at `(0, 0, 5)`.

## Between the passes

The second pass, by keyboard alone, starts from nothing too.

1. In the server's window, press **Ctrl+C**. Remove its folder, and start it again:

   ```powershell
   Remove-Item -Recurse -Force target\checkpoint-a
   ```

   ```powershell
   cargo run -p tetera-server --features samples --bin tetera-server-samples -- --config configs/checkpoint-a.toml
   ```

2. Open a private window, **Ctrl+Shift+N** in Edge or Chrome, so that the theme starts as this browser's default again. Type `http://127.0.0.1:5000/` and press **Enter**.

Then take steps 1 to 6 again, each by its **By keyboard**, and come back here for the Fault level.

## The Fault level

The status indicator's Fault, end to end, as `fault.spec.ts` takes it:

1. On **Settings**, **Simulation**, under **Faults** and **Stage**, click **Hit a hard limit**.
2. Click the status indicator at the foot of the rail, read its details, and close them.
3. Click **Clear the faults**.
4. Go to **Control**. Click **Home the stage** in the notice, then **Home** in its confirmation, **Home the stage?**

**Shows:**

- **The hard limit:** the indicator turns to **Fault** at once. Its details, **The microscope’s status**, say the stage is at Fault: `in alarm: home it to clear it`, and `it failed: hardware: the stage is in alarm: it hit a hard limit (grblHAL's alarm 1)`. The camera stays Healthy, no job is running, and the instrument's lock is free.
- **Clear the faults** moves nothing, and the stage stays in alarm: the indicator still says **Fault**.
- **Control** shows a warning, **The stage is in alarm**: `It may have lost its place: home it before moving it again.`
- **Homed,** the stage goes to `(0, 0, 0)`, the warning goes, and the indicator says **Healthy** again.

Then stop the server: **Ctrl+C** in its window. The baseline and the soak start servers of their own, and a server left running would share the laptop with them.

## The baseline

The preview's frame rate and latency, the simulated camera's frames, and a capture's time, at 10× and at 40×. It is recorded, not asserted: budgets come with `cargo xtask perf`. It takes about two minutes, against a server of its own on a port the system picks, serving the app built above.

```powershell
cargo build -p tetera-server
```

```powershell
Set-Location web
```

```powershell
$env:TETERA_BASELINE = 1; npx playwright test e2e/checkpoint-a/baseline.spec.ts --reporter=list; Remove-Item Env:TETERA_BASELINE
```

**Shows** a table of the three scenes, Blobs at 10×, Tissue at 10× and Tissue at 40×, then `1 passed`. [P1.30's notes](../notes/P1.30.md#the-baseline) hold the laptop's figures, and what each row measures.

## The soak

Thirty minutes of live view, jogging and captures, with the camera disconnected every five minutes and brought back, then a verdict on what grew. `TETERA_SOAK_MINUTES` makes it shorter.

```powershell
$env:TETERA_SOAK = 1; npx playwright test e2e/checkpoint-a/soak.spec.ts --reporter=list; Remove-Item Env:TETERA_SOAK
```

**Shows,** after thirty minutes, how many jogs, captures and outages it made, then a table of what it watched. Each row gives the figure at the start, early and late in the run, the margin it is judged by, the trend, and **steady** or **grows**. Every row says **steady**, and it ends `1 passed`. The soak's first run found the page's nodes and listeners growing, as the app kept every dialog it had closed ([P1.30's notes](../notes/P1.30.md#the-soak)). [P0.03's follow-up](../notes/P0.03.md#after-p130) lets them go, and the soak has passed since.

```powershell
Set-Location ..
```

## When you're done

The server's data from the second pass is in `target\checkpoint-a`: its datasets, its settings and its log, `logs\tetera-server.log`. Remove the folder when it is no longer wanted, as at the start. Close the private window; the first pass's window keeps the Dark theme until Settings' **Theme** is set back to **As the computer is**.
