# Checkpoint B

What M2 delivered, shown on the laptop: the real devices' drivers, each on its stand-in, and one real camera; extensions in Rust and in Python, and a device library, installed from packages; the server on the lab's network with a token; Power and the host's health; and the server as a Windows service ([phases/m2.md](../phases/m2.md)). The Allied Vision Alvium 1800 U-507m on USB takes the MIChrome 20's place in M2, and the stage stays on grblHAL's simulator until the real one is connected (P2.20). The orchestrator runs this script and records what it saw in [notes/P2.19.md](../notes/P2.19.md#checkpoint-b), and the owner runs it later ([plan §6.1](../plan.md#61-milestones-waves-and-phases)).

The script takes the checkpoint's seven steps in order. Each of steps 1 to 6 says what to do by pointer, then by keyboard alone, then what it shows: take each step by pointer, then again by keyboard, before going on. The end-to-end tests in `web/e2e/checkpoint-b/` take the same steps, each in a spec of its own ([The end-to-end tests](#the-end-to-end-tests)). After the seven steps come the tests and the baseline.

**What it opens.** Steps 1 to 3 open devices: pylon's camera emulator, Vimba X's camera simulator and the Alvium, and grblHAL's simulator. Each is used by one process at a time, so no other session may be using it while its step runs. Step 5 has Windows Firewall ask whether the server may be reached, and step 7 installs a Windows service: both change the machine's settings, so both are the owner's, with the owner's word. grblHAL's simulator listens on every interface, so Windows Firewall may ask about it too on its first start, in step 3: the answer is the owner's, and loopback, all step 3 uses, works either way ([grblhal.md](../hardware/grblhal.md#running-it-on-windows)). Every other step changes nothing outside the checkout's `target\`.

It takes about an hour and a half, without the time a first build takes, and step 7's half hour with the owner.

## Before you start

A PowerShell window, in the checkout, on `main` with M2 merged:

```powershell
Set-Location D:\repos\tetera3
```

```powershell
git status --short --branch
```

**Shows** `## main...origin/main`, and nothing more. Run before P2.19 is merged, in its worktree, it shows its branch, `p/2.19-checkpoint-b`, instead.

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
Remove-Item -Recurse -Force target\basler-emulated, target\allied-vision-simulated, target\allied-vision-alvium, target\grblhal-simulated, target\checkpoint-b, target\checkpoint-b-packages, target\lab -ErrorAction SilentlyContinue
```

A second PowerShell window, in the same folder, for the commands that go beside a running server. Steps 1 to 6 each start the server in the first window, where it holds the window until **Ctrl+C** stops it. Before each step's server starts, the one before it must have stopped, as each serves on port 5000:

```powershell
Get-NetTCPConnection -LocalPort 5000 -State Listen -ErrorAction SilentlyContinue
```

**Shows** nothing once the port is free.

**The status indicator reads the host too,** in every step: each server checks the data root's disk, the memory and the GPU, as `TETERA_HOST_HEALTH` isn't set (step 6). While the laptop is short of memory, as it is while other work builds, or of disk, the indicator says **Degraded** or **Fault** for the host alone, and its details name the memory or the disk. Where a step says the indicator says **Healthy**, the devices in its details are, and the host is, once the laptop has room.

## The devices, listed

Each camera driver lists the cameras it finds, and opens none: what a configuration names, the camera's serial number, its class or its Vimba X ID, comes from here (P2.04, P2.05). In the first window, pylon's, with its emulator on, two cameras:

```powershell
$env:PYLON_CAMEMU = '2'
```

```powershell
cargo run -p tetera-pylon --example list
```

**Shows** pylon's version and where its library is, `its emulator: on, with 2 cameras, as PYLON_CAMEMU says`, then:

```text
serial     device_class  camera
0815-0000  BaslerCamEmu  Basler Emulation (0815-0000)
0815-0001  BaslerCamEmu  Basler Emulation (0815-0001)
```

and that the device `pylon` opens the camera its settings name, of the class they name. `PYLON_CAMEMU` stays set in this window, for step 1's server.

Vimba X's, through the transport layers its `VmbC.xml` names, which find the Alvium on USB and the Camera Simulator TL's cameras:

```powershell
cargo run -p tetera-vimba --example cameras
```

**Shows** Vimba X's version, `1.3.2` and its build, its transport layers as `VmbC.xml` names them, each with its version, its maker and its file, then each camera: its Vimba X ID, its model, its serial number, its name, and the transport layer that found it. The Alvium is the one whose model is `1800 U-507m` and whose serial number is `01494`, through the USB transport layer, listed before the simulator's three, `DEV_Cam1` to `DEV_Cam3`:

```text
DEV_1AB22C00CBC8: 1800 U-507m, serial number 01494, Allied Vision 1800 U-507m, through AVT USB Transport Layer
```

**Its Vimba X ID,** the text before its colon, `DEV_1AB22C00CBC8` on this laptop, is what step 2 names. As Vimba X lists the Alvium first, a camera's settings that name none open it: so each of step 2's cameras is named.

The same, given the simulator's own transport layer alone:

```powershell
cargo run -p tetera-vimba --example cameras -- "C:\Program Files\Allied Vision\Vimba X\cti\VimbaCameraSimulatorTL.cti"
```

**Shows** one transport layer, `Camera Simulator TL 1.0.1, by Allied Vision`, and three cameras, the first:

```text
DEV_Cam1: Camera Simulator (G1-030_VSWIR), serial number 0D512, Allied Vision Camera Simulator (G1-030_VSWIR)(DEV_Cam1), through Camera Simulator TL
```

grblHAL's simulator isn't a device the PC lists: step 3 starts it, on a TCP port, and the stage's settings name that port.

**The lab's configuration,** [configs/lab.toml](../../configs/lab.toml), which step 5 starts, has the server listen on every network the PC is on, with the token:

```powershell
Get-Content configs\lab.toml | Select-String -Pattern '^\[|^[a-z]'
```

**Shows** its tables and their keys, among them `[network]` and `address = "0.0.0.0"`.

## 1. Basler's emulated camera, live

The server with [configs/basler-emulated.toml](../../configs/basler-emulated.toml), and the camera's settings naming the emulator's first camera, `0815-0000`, of its class, `BaslerCamEmu`, so that no other camera pylon lists is opened in its place: a Basler camera attached, or a camera through another GenTL producer. The settings go in before the first start, as Settings › Camera would write them:

```powershell
New-Item -ItemType Directory -Force target\basler-emulated\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\basler-emulated\settings\device.pylon.json '{"version":1,"values":{"serial":"0815-0000","device_class":"BaslerCamEmu"}}'
```

```powershell
cargo run -p tetera-server -- --config configs/basler-emulated.toml
```

**Shows** the server's log at Info: the stage and the camera made, the camera `pylon`'s, then:

```text
tetera-server: listening on http://127.0.0.1:5000
```

In the second window:

```powershell
Start-Process http://127.0.0.1:5000/
```

**By pointer:**

1. Nothing to do: the app opens on View.
2. Click **Control** in the rail. In its **Camera** part, click **Exposure**, type a new exposure in milliseconds, half what it shows, or twice it if it shows under 20, and press **Enter**.
3. Click **Capture**, in the **Capture** part.
4. Click **Gallery**. Click the capture's picture, look at it, and close the viewer.

**By keyboard:**

1. Nothing to do: the app opens on View.
2. Press **Shift+↓**, from View to Control. Press **Tab** until **Exposure** has the focus, **Ctrl+A**, type the new exposure, and press **Enter**.
3. Press **Tab** until **Capture** has the focus, then **Enter**.
4. Press **Shift+↓** three times, to Gallery. Press **Tab** until the capture's picture has the focus, then **Enter**; then **Escape**, and the focus is back on the picture.

**Shows:**

- **View:** pylon's emulated camera live, its test image drawn afresh, and the frame rate in the image's lower left corner, above 0 fps: about 5 on the debug build `cargo run` makes, as the emulator's frames are 4,096 × 4,096 pixels, and about 18 on the release build ([P2.19's baseline](../notes/P2.19.md#the-baseline)). The status indicator at the foot of the rail says **Healthy**, the stage and the camera each **Healthy** in its details.
- **Control:** the exposure keeps the value typed, as the camera says it took it, and the image goes on live. Each frame says the exposure it was taken at, in its header, which the end-to-end test reads: the frames follow the new exposure within a few frames. The emulator's test image needn't brighten with the exposure, as a real camera's does.
- **Capture:** the Capture part says `Captured <name> is kept in the Gallery.`
- **Gallery:** the capture first, its Size the camera's, `<width> × <height> px`, and its Exposure the value typed on Control, in ms. The viewer shows it whole.

Then stop the server: **Ctrl+C** in its window.

## 2. Allied Vision's cameras, live

The same, on two cameras through Vimba X, one after the other: first its simulated camera, then the Alvium.

**Vimba X's simulated camera,** with [configs/allied-vision-simulated.toml](../../configs/allied-vision-simulated.toml), and the camera's settings naming `DEV_Cam1` through the simulator's transport layer alone, so that the Alvium beside it is never opened in its place:

```powershell
New-Item -ItemType Directory -Force target\allied-vision-simulated\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\allied-vision-simulated\settings\device.vimba.json '{"version":1,"values":{"serial":"DEV_Cam1","transport_layers":"C:\\Program Files\\Allied Vision\\Vimba X\\cti\\VimbaCameraSimulatorTL.cti"}}'
```

```powershell
cargo run -p tetera-server -- --config configs/allied-vision-simulated.toml
```

Then step 1's **By pointer** and **By keyboard** again, from opening the app, `Start-Process http://127.0.0.1:5000/`, in the second window.

**Shows** the same as step 1, on `DEV_Cam1`: its image `656 × 520`, live at about 29 frames a second, the most the app asks for; the exposure taken, and the frames following it; the capture in the Gallery. The simulator takes its time over a long exposure, so its frames come no faster than the exposure allows. Then **Ctrl+C** in the server's window.

**The Alvium 1800 U-507m,** with [configs/allied-vision-alvium.toml](../../configs/allied-vision-alvium.toml), and the camera's settings naming the Alvium by the Vimba X ID that [the listing](#the-devices-listed) gave, `DEV_1AB22C00CBC8`, through the transport layers `VmbC.xml` names, `transport_layers` empty. Another camera's ID goes in its place:

```powershell
New-Item -ItemType Directory -Force target\allied-vision-alvium\settings | Out-Null
```

```powershell
Set-Content -Encoding ascii target\allied-vision-alvium\settings\device.vimba.json '{"version":1,"values":{"serial":"DEV_1AB22C00CBC8","transport_layers":""}}'
```

```powershell
cargo run -p tetera-server -- --config configs/allied-vision-alvium.toml
```

Point the Alvium at the lit room. Then step 1's **By pointer** and **By keyboard** again, setting its exposure to a quarter of what it shows where the image is bright, or to four times it, to 200 ms at most, where it is dark.

**Shows** the room live, as the Alvium sees it, at its full size. Its exposure taken, the image follows: brighter for a longer exposure, darker for a shorter one, within a frame or two, and the frame rate falls if the exposure is longer than a frame's time. The capture in the Gallery has the Alvium's size and the exposure typed. Then **Ctrl+C** in the server's window.

**The room must be lit.** In the evening light of 2026-12-27, the Alvium's image at its opening 10 ms was nearly black, a mean of about 3 of 255, at the edge of what the end-to-end test takes ([P2.19's notes](../notes/P2.19.md#checkpoint-b)).

Then leave the camera as it powers up, as P2.26 did: the exposure and the rest the server wrote stay in the camera until it powers down. P2.26's `measure` example streams each format for the seconds given, prints what it measured, and loads the camera's default user set as it ends:

```powershell
cargo run -p tetera-vimba --example measure -- DEV_1AB22C00CBC8 1
```

**Shows** the camera, `# 1800 U-507m Some("01494")`, a table of its streams, and a line on its software trigger, then ends, leaving the camera as its default user set has it.

## 3. The stage on grblHAL's simulator

The stage `grbl` on grblHAL's own simulator, as built, homing off: it jogs by the arrow keys and the D-pad, and halts; then an alarm the simulator raises shows on the status indicator, and **Unlock the stage** clears it where the stage stands, as the simulator can't home: it has no switches. The simulator runs in a third PowerShell window, opened in the checkout, in a folder of its own, as it writes its settings' file where it runs, on a TCP port of the manual checks', 5009:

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

**The alarm** comes from grblHAL's own lines, sent over its port from the second window while no server is connected, as the simulator serves one client at a time: a probe 5 mm along y towards minus, from where the stage stands, which never touches, as nothing closes the simulator's probe input, so it ends in alarm; then a reset, which keeps the alarm and the position:

```powershell
$link = [Net.Sockets.TcpClient]::new('127.0.0.1', 5009); $io = $link.GetStream(); $send = [IO.StreamWriter]::new($io); $read = [IO.StreamReader]::new($io); $ask = { param($what, $until) $send.Write($what); $send.Flush(); do { $line = $read.ReadLine(); $line } until ($line -match $until) }; & $ask '?' '^<'; & $ask "G91 G38.2 Y-5 F500`n" '^(ok|error)'; & $ask ([string][char]0x18) '^Grbl'; & $ask '?' '^<'; $link.Close()
```

**Shows** what grblHAL says, a line at a time: a report, `<Idle|MPos:…>`, where the stage stands, asked first, so that what the simulator says to its first client as it starts, `error:7` in a fresh folder and its welcome, isn't taken for the probe's answer; at the probe's end, `ALARM:5`, the probe's place, `[PRB:…:0]`, its last field 0 as nothing touched, and `ok`; after the reset, its welcome, `GrblHAL 1.1f ['$' or '$HELP' for help]`, and `[MSG:'$H'|'$X' to unlock]`; and a report, `<Alarm|MPos:…>`, its y 5 mm less than the first's. The reset waits for the probe's `ok`: a reset while the stage moves alarms only sometimes on the simulator ([grblhal.md](../hardware/grblhal.md#where-the-simulator-differs-from-the-documentation)). It also puts back the modes the probe's line set, as the simulator starts with them.

**By pointer:**

1. Open the app, `Start-Process http://127.0.0.1:5000/`, and click **Control**. Click the status indicator at the foot of the rail, read its details, and close them.
2. Click the D-pad's **Move left**, then **Move up**: one step each, towards the travel's room, as it runs from 0 towards minus, 200 mm along each axis.
3. In **Move to**, type `-199000` in `x`, a millimetre short of the travel's far end, and click **Move**: about 24 s at the stage's fastest, 500 mm/min. Once the stage is moving, click **Stop**.
4. Press **Ctrl+C** in the server's window, run **the alarm**'s line in the second window, start the server again with the same command, and reload the app, **F5**. Click the status indicator, read its details, and close them.
5. Once Control's notice offers **Unlock the stage**, click it, then **Unlock** in its confirmation, **Unlock the stage?** Until the app has read what the stage can do, the notice offers **Home the stage**, as for a stage that homes.

**By keyboard:**

1. Press **Shift+↓**, from View to Control. Press **Tab** until the status indicator has the focus, then **Enter**; read its details, and press **Escape**.
2. Press **Tab** until the D-pad's **Move left** has the focus, then **Enter**. Then press **←**, and **↑**: one step each.
3. **Tab** to **Move to**'s `x`, **Ctrl+A**, type `-199000`, and **Tab** to **Move**, then **Enter**. Once the stage is moving, press **Enter** again: **Move** is **Stop** while it moves, and keeps the focus.
4. The alarm again, as in the pointer's step 4, and **F5**. Press **Tab** until the status indicator has the focus, then **Enter**; read its details, and press **Escape**.
5. Once the notice offers **Unlock the stage**, press **Tab** until it has the focus, then **Enter**; **Tab** to **Unlock**, then **Enter**.

**Shows:**

- **Healthy:** the indicator says **Healthy**; its details, **The microscope’s status**, say the stage `grbl` is Healthy.
- **Jogged:** each press moves the stage one step along its axis, 100 µm as the D-pad's steps are set, and the position under the image follows.
- **Halted:** **Stop** stops the stage at once, short of its target, still, and not in alarm; **Stop** is **Move** again.
- **The alarm:** the indicator says **Fault**. Its details, **The microscope’s status**, say the stage `grbl` is at Fault, for one reason: `in alarm: unlock it to clear it`. The stage found the alarm as it started, which gives no error of its own; an alarm it saw come would add its error after it, `it failed: hardware: …`. Control shows a warning, **The stage is in alarm**: “It may have lost its place, and it can’t home: unlock it to move it again from where it stands.”, with **Unlock the stage** in it. The position under the image is 5 mm further along y towards minus than before the alarm's line.
- **Unlocked where it stands:** the confirmation says “It stays where it is, but the position it shows may be off: it can’t home to find its place again.” After **Unlock**, the warning goes, and the indicator says **Healthy**, its details giving the stage no reason. The stage doesn't move: the position under the image is the alarm's. Had it not unlocked, a notice would say **The stage didn’t unlock**.

Then **Ctrl+C** in the server's window, and in the simulator's, and close the simulator's window.

## 4. Extensions

The server with [configs/checkpoint-b.toml](../../configs/checkpoint-b.toml), which names a device library's camera, `example-camera`, before the library is installed, keeps its data in `target\checkpoint-b`, and makes every power action a dry run, for step 6. First the three packages, made with the kit as an author makes them, in the second window: a Rust extension's, the sample `ext-hello`; a Python extension's, the sample `py-threshold`; and the device library's, P2.25's fixture `ext-fixture-devices`, as a third party's would be:

```powershell
cargo run -p tetera-kit -- pack extensions\samples\ext-hello extensions\samples\py-threshold extensions\fixtures\ext-fixture-devices --into target\checkpoint-b-packages
```

**Shows,** once the kit and the two libraries have built and uv has checked the Python extension's lock, `Packed org.tetera.samples.hello 0.1.0:`, `Packed org.tetera.samples.threshold 0.1.0:` and `Packed org.example.devices 0.1.0:`, each with its files and their sizes, its SHA-256, and its package, a `.tetx` in `target\checkpoint-b-packages`.

And a file that isn't a package, as a person might choose by mistake:

```powershell
Set-Content -Encoding ascii target\checkpoint-b-packages\notes.tetx 'These are notes, not a package.'
```

In the first window:

```powershell
cargo run -p tetera-server -- --config configs/checkpoint-b.toml
```

**Shows** the server's log: an error that the camera wasn't made, as no device `example-camera` is registered, and the status's warning after it, then the listening line.

**By pointer:**

1. Open the app, `Start-Process http://127.0.0.1:5000/`. Click the status indicator, read its details, and close them.
2. Click **Settings**, then **Extensions**. Under **Install a package**, click **Choose File**, choose `org.tetera.samples.hello-0.1.0.tetx` in `target\checkpoint-b-packages`, and click **Install it**. The same for the Threshold package, then the Devices package.
3. The same for `notes.tetx`.
4. Restart the server where it runs: **Ctrl+C** in its window, and the same command again.
5. Click **View**.
6. Back on **Settings**, **Extensions**, scroll to **The live view’s node**. Choose **samples.threshold 1.0.0** in **Node**, leave its **Level** at 0.5, and click **Use it**. Then click **View**.

**By keyboard,** from nothing again: **Ctrl+C** in the server's window, `Remove-Item -Recurse -Force target\checkpoint-b`, the server started again, and the app opened again:

1. Press **Tab** until the status indicator has the focus, then **Enter**; read its details, and press **Escape**.
2. Press **Shift+↓** six times, to Settings, then **Tab** to **Extensions** and **Enter**. **Tab** to the chooser, **Enter**, choose the first package in the file dialog; **Tab** to **Install it**, **Enter**. The same for the other two.
3. The same for `notes.tetx`.
4. Restart the server where it runs, as by pointer.
5. **Tab** to **Node**, **Enter**, the arrows to **samples.threshold 1.0.0**, **Enter**; **Tab** to **Use it**, **Enter**.
6. **Shift+Tab** to **Extensions** in the section's list, then **Shift+↑** six times, to View.

**Shows:**

- **Before the library is installed,** the indicator says **Degraded**. Its details say the camera, `example-camera`, is Degraded: ``it wasn't made: no device `example-camera` is registered``. The stage `sim-stage` is Healthy.
- **Each package uploaded:** `<Name> 0.1.0 is installed, for the next start.` Each is listed, Hello and Devices as a Rust library, Threshold as a Python module, each **Waits for a restart**, this start **Not installed yet**, the next **Loads it**. The page says what waits for the restart, each by its ID, and that the service can't be restarted from here, as the server runs in a console: restart it where it runs.
- **The file that isn't a package** is refused: **The package wasn’t installed**, `the package is refused by its zip guard:` and why. The three stay as they were.
- **After the restart** the page comes back by itself, and all three say **Loaded**. Devices provides `example-camera, example-light, example-panics, example-stage`. The indicator says **Healthy**.
- **View** shows the library's camera live: diagonal bands of grey, each ramping from black to white, 640 × 480, moving a pixel a frame, 30 frames a second.
- **The node:** `The live view runs samples.threshold 1.0.0, by org.tetera.samples.threshold: level 0.5.` The small image beside it, and View, show the ramp with its darker half black, as the node keeps only what is above half the brightest sample.

Leave the server running for step 6.

## 5. The lab's network

The server with [configs/lab.toml](../../configs/lab.toml), on every network the laptop is on, where every caller gives the token (P2.21, ADR-0033). Stop step 4's server, **Ctrl+C**, then:

```powershell
cargo run -p tetera-server -- --config configs/lab.toml
```

**Shows** the listening line `tetera-server: listening on http://0.0.0.0:5000`: where it listens, every IPv4 network, not an address to open. **Windows Firewall asks,** the first time this server listens beyond loopback, whether to allow it on networks: **the owner's to answer,** as either answer writes a rule. The laptop's own browser reaches it by the laptop's own address whatever the answer; another machine on the lab's network needs it allowed.

In the second window, the laptop's own addresses, and the token, which an administrator reads in `network\token.txt` in the data root:

```powershell
Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -ne '127.0.0.1' -and $_.PrefixOrigin -ne 'WellKnown' } | Select-Object IPAddress, InterfaceAlias
```

```powershell
$token = (Get-Content target\lab\network\token.txt).Trim(); $token
```

A call without the token, then with it, each printing the status code it was answered with. Put one of the addresses in place of `<address>`:

```powershell
curl.exe -s -o NUL -w "%{http_code}`n" http://<address>:5000/api/v1/status/status
```

```powershell
curl.exe -s -o NUL -w "%{http_code}`n" -H "Authorization: Bearer $token" http://<address>:5000/api/v1/status/status
```

**By pointer:** open a private window, **Ctrl+Shift+N** in Edge or Chrome, so that no token is kept from before, and go to `http://<address>:5000/`. Paste the token in **Token**, and click **Sign in**. Click **Control**, then **Capture**, then **Gallery**. Then click **Sign out of the microscope** at the foot of the rail.

**By keyboard:** the dialog opens with **Token** focused: paste the token, **Ctrl+V**, and press **Enter**. **Shift+↓** to Control, **Tab** to **Capture**, **Enter**.

**Shows:**

- **Without the token,** the call is refused: `401`. **With it,** `200`.
- **The app** opens on **Sign in to the microscope**: `The microscope is on the lab’s network, and asks this browser for its token.`, and where an administrator finds it.
- **A wrong token** is refused: `The microscope refused that token. Check it, and try again.`
- **Once it is given,** the app works: View live, the indicator **Healthy**, and the capture in the Gallery with its picture, which the app fetches with the token. Opened again, the browser isn't asked; signed out, it is.

Then **Ctrl+C** in the server's window, and close the private window.

## 6. Power and the host's health

On step 4's server, [configs/checkpoint-b.toml](../../configs/checkpoint-b.toml), whose power actions are dry runs, `[power] dry_run = true`, and whose host is read, as `TETERA_HOST_HEALTH` isn't set. Started again on step 4's data, so that its library's camera is made:

```powershell
cargo run -p tetera-server -- --config configs/checkpoint-b.toml
```

**By pointer:**

1. Open the app, `Start-Process http://127.0.0.1:5000/`. Click the status indicator, read its details, and close them.
2. Click **Power**, at the foot of the rail's tabs. Click **Reboot the PC…**, read its dialog, and click **Reboot**. The same for **Shut the PC down…**, and **Shut down**.
3. In the second window, a burst of a thousand frames, which runs half a minute on the library's camera:

   ```powershell
   $burst = Invoke-RestMethod -Method Post http://127.0.0.1:5000/api/v1/capture/run -ContentType application/json -Body '{"settings":{"frames":1000},"title":"A burst for Power"}'
   ```

   While it runs, click **Reboot the PC…** again. Then **Force it**, and **Reboot**. Then end the burst:

   ```powershell
   Invoke-RestMethod -Method Delete $burst.href
   ```

**By keyboard:**

1. Press **Tab** until the status indicator has the focus, then **Enter**; read its details, and press **Escape**.
2. Press **Shift+↓** nine times, from View to Power. **Tab** to **Reboot the PC…**, **Enter**; **Tab** to **Reboot**, **Enter**. The same for **Shut the PC down…**.
3. The burst again, from the second window; then **Shift+Tab** back to **Reboot the PC…**, **Enter**; **Tab** to **Force it**, **Enter**; **Tab** to **Reboot**, **Enter**. Then end the burst.

**Shows:**

- **The host beside the devices:** the details list **The microscope’s computer** after the devices: the data root's disk, the memory and the GPU, each with its level and its reading, in words. On this laptop, a disk with less than 10 GiB free, or the memory nearly full while other work runs, is Degraded, and says why.
- **Power** says **Every action here is a dry run**, as the configuration says so. Each action says what it does and the commands it would run. **Restart the service** is unavailable here, as the server runs in a console, not as the service.
- **Asked,** each dialog, **Reboot the PC?** and **Shut the PC down?**, says `A dry run: the service logs the commands, and runs none.`, the commands, and the seconds left to confirm. **Confirmed,** the card says `Done as a dry run: the service logged the commands, and ran none.`, and the focus is back on its button. Nothing restarts or shuts down.
- **While the burst runs,** Reboot is refused: **Refused while a hardware job is under way**, `Reboot is refused while a hardware job is queued or running: A burst for Power (running, job <its ID>). Wait for it to end, cancel it, or force the action.` **Force it** asks again, saying `Forced: it runs although a hardware job is queued or running.`, and still a dry run. The burst ended, the indicator's details list no job.

Then **Ctrl+C** in the server's window.

## 7. The service

**With the owner's word, as it changes the machine:** it installs the Windows service `Tetera`, as LocalSystem, started with Windows. It needs an elevated PowerShell, nothing listening on port 5000, and a data root of its own, `C:\Tetera-service-trial`, so that `C:\ProgramData\Tetera` stays as it is (P2.15's notes). **The release's configuration runs Power's actions for real:** in this step, press only **Restart the service…**, never Reboot or Shut down.

The release, made from an ordinary PowerShell, as it needs no administrator:

```powershell
powershell -ExecutionPolicy Bypass -File packaging\release.ps1
```

**Shows** the server and the app built, then the release laid out in `target\release-package\Tetera-0.1.0`.

In an elevated PowerShell, **Run as administrator**, in the release's folder:

```powershell
Set-Location D:\repos\tetera3\target\release-package\Tetera-0.1.0
```

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -DryRun -DataRoot C:\Tetera-service-trial
```

**Shows** each step it would take, and the command it would run, word for word; it changes nothing. Then, for real:

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -DataRoot C:\Tetera-service-trial
```

**Shows** each step as it runs, with what its program says under it: among them, the service installed, the port it will serve on, 5000, and the service started.

```powershell
sc.exe qc Tetera
```

**Shows** `START_TYPE` `2   AUTO_START` and `SERVICE_START_NAME` `LocalSystem`.

```powershell
Start-Process http://127.0.0.1:5000/
```

**Shows** the app, served by the service, on the simulated instrument. The status indicator's details list the host: the disk of `C:\Tetera-service-trial`, the memory and the GPU, as the service reads them.

**Power's restart:** the service's process ID, then **Power**, **Restart the service…**, and **Restart the service** in its dialog, then the ID again:

```powershell
sc.exe queryex Tetera | Select-String PID
```

**Shows** the card saying `Confirmed: Tetera’s service stops, then starts again.`, then that it is restarting, then `Tetera’s service is back: it started again at` its time. The page comes back by itself, and the process ID is a new one.

**Uninstalled,** from the release's folder, still elevated:

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1
```

**Shows** the service stopped and uninstalled, and the program folder, `C:\Program Files\Tetera`, removed; the data root kept. `sc.exe query Tetera` then says `1060`, no such service. Read the service's log, `C:\Tetera-service-trial\logs\tetera-server.log`, then remove the trial's folder, elevated:

```powershell
Remove-Item -Recurse -Force C:\Tetera-service-trial
```

**Starting at boot** is the owner's to check, at the PC's next start with the service installed, as restarting the laptop ends every session on it.

**The installed test,** much the same as a test, on a port the system picks and with Power as a dry run, once no service `Tetera` is installed: built from an ordinary PowerShell, then run elevated (P2.15's notes):

```powershell
cargo test -p tetera-server --test service_installed --no-run
```

```powershell
$env:TETERA_SERVICE = '1'; cargo test -p tetera-server --test service_installed -- --nocapture
```

## The end-to-end tests

Steps 1 to 6 as end-to-end tests, each on a server of its own, on a port the system picks, with its data in the temp folder: by pointer, by keyboard alone, and their looks in both themes, with axe on each route and dialog. The steps that open a device run only with its variable, one device at a time, and never beside a server of this script's. Steps 4 to 6 open none, and run in the gates' `npm run e2e`:

```powershell
Set-Location web
```

```powershell
npx playwright test e2e/checkpoint-b/extensions.spec.ts e2e/checkpoint-b/network.spec.ts e2e/checkpoint-b/power.spec.ts --reporter=list
```

**Shows** `15 passed`: the three steps by pointer and by keyboard, six; their looks in both themes, eight; and that `configs/lab.toml` listens on the lab's network.

The device steps, each alone:

```powershell
$env:TETERA_PYLON = '1'; npx playwright test e2e/checkpoint-b/basler.spec.ts --reporter=list; Remove-Item Env:TETERA_PYLON
```

```powershell
$env:TETERA_VIMBA = '1'; $env:TETERA_VIMBA_CAMERA = 'DEV_1AB22C00CBC8'; npx playwright test e2e/checkpoint-b/vimba.spec.ts --reporter=list; Remove-Item Env:TETERA_VIMBA, Env:TETERA_VIMBA_CAMERA
```

```powershell
$env:TETERA_GRBL_SIM = '1'; npx playwright test e2e/checkpoint-b/grbl.spec.ts --reporter=list; Remove-Item Env:TETERA_GRBL_SIM
```

**Shows** for each, its runs by pointer and by keyboard and its looks passed. The Alvium's runs need the lit room, unsaturated, as step 2; after them, step 2's `measure` command leaves it as it powers up.

## The baseline

Each camera's frame rate and the preview's latency on it, against a server of its own serving the app built above: recorded, not asserted, as budgets come with `cargo xtask perf`. Each camera with its variable, as its step's tests, and the device library's camera, which needs none. About a minute a camera, on the debug build first:

```powershell
$env:TETERA_BASELINE = '1'; $env:TETERA_PYLON = '1'; $env:TETERA_VIMBA = '1'; $env:TETERA_VIMBA_CAMERA = 'DEV_1AB22C00CBC8'
```

```powershell
npx playwright test e2e/checkpoint-b/baseline.spec.ts --workers=1 --reporter=list
```

**Shows** a table for each camera, then `4 passed`: its preview's size, the camera's exposure, the frame rate as the page shows it and as sent, the latency from the exposure's end to the page's acknowledgement, the camera's frames one to the next and those it lost, and the service's own time for each preview, on the GPU. [P2.19's notes](../notes/P2.19.md#the-baseline) hold the laptop's figures.

Then the release build, measured the same, with the device library's release build too:

```powershell
cargo build --release -p tetera-server -p ext-fixture-devices
```

```powershell
$env:TETERA_SERVER = (Resolve-Path ..\target\release\tetera-server.exe).Path; npx playwright test e2e/checkpoint-b/baseline.spec.ts --workers=1 --reporter=list
```

```powershell
Remove-Item Env:TETERA_SERVER, Env:TETERA_BASELINE, Env:TETERA_PYLON, Env:TETERA_VIMBA, Env:TETERA_VIMBA_CAMERA
```

Then step 2's `measure` command, from the checkout, as each server set the Alvium up as it opened it.

```powershell
Set-Location ..
```

## When you're done

Each step's data is in its folder under `target\`: its datasets, its settings and its log. Remove them as at the start once they are no longer wanted, and `target\checkpoint-b-packages`. `PYLON_CAMEMU` is set only in the first window, which closing ends. Step 7's service is uninstalled, and its trial folder removed; Windows Firewall's rule for `tetera-server.exe`, if step 5's answer made one, is the owner's to keep or remove.
