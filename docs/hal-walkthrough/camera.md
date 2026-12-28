# The camera, walked through

The HAL's `Camera` (`crates/tetera-hal/src/camera.rs`, ADR-0008), mapped to the four cameras that implement it. Each setting and each method gets a row. Each gap is named, under [The gaps](#the-gaps).

- **Tucsen MIChrome 20, on TUCam** (`tetera-tucsen`, P2.01 and P2.02). From Tetera's `docs/hardware.md` at `407aeb6`, measured on the camera.
- **Basler, on pylon** (`tetera-pylon`, P2.04). From P0.05's spike on pylon's camera emulator ([basler.md](../hardware/basler.md)), and microscope's P07 notes.
- **Allied Vision, on Vimba X** (`tetera-vimba`, P2.05). From P0.05's spike on Vimba X's camera simulator ([allied-vision.md](../hardware/allied-vision.md)).
- **The simulator** (`tetera-sim-camera`, P1.13).

Basler and Allied Vision are both GenICam cameras. They share a feature's name, as GenICam's Standard Features Naming Convention (SFNC) gives it.

**Where the names come from.** P0.08 wrote this page from microscope's notes and from SFNC, and marked with † each name not yet seen on an SDK. P0.14 checked every pylon and Vimba X name against P0.05's tables of the simulated cameras' features. Now a † marks a name that neither pylon's emulator nor Vimba X's simulator has. It is SFNC's name, to be seen on a real camera in M2. "Absent on the simulator" means only that the simulated cameras lack it: a real camera may have it.

**Each column's shape is in the suite.** `crates/tetera-hal/tests/camera_shapes.rs` runs the camera's contract suite on fakes with the capabilities each column gives, on smaller sensors. There are four: pylon's emulator, Vimba X's G1-510c and G1-030 VSWIR, and the MIChrome 20.

## The capabilities

| `CameraCapabilities` | TUCam | pylon | Vimba X | Simulator |
|---|---|---|---|---|
| `model`, `serial` | No texts: `TUCAM_Dev_GetInfo` gives none, `TUIDI_CAMERA_MODEL` included. The driver names the camera by its USB ids, and its serial by the USB serial | The device info's: `Emulation` and `0815-0000` on the emulator, where `DeviceModelName` reads `CamEmu` and there's no `DeviceSerialNumber` | `DeviceModelName` and `DeviceSerialNumber`, which VmbC's camera info also gives: `Camera Simulator (G1-510c)` and `02775` | Its configuration's |
| `modes` | `TUIDC_RESOLUTION` 0 to 2: 5472 × 3648, 2736 × 1824 and 1824 × 1216. Modes 1 and 2 are `Binned`: they see mode 0's whole field | One `Full` mode, `WidthMax` × `HeightMax`: 4096 × 4096 on the emulator. Both are writable there, so a driver reads them and never sets them. Binning is the `binnings` below, not a mode | One `Full` mode, `WidthMax` × `HeightMax`, read-only: the preset's size, or the size of the image the simulator is given | A full mode and binned modes, by its configuration |
| A mode's formats | `TUIDC_BITOFDEPTH` 8 or 16 gives `Bayer8` or `Bayer16` RGGB with 16 significant bits | `PixelFormat`'s choices, among them Mono8, Mono12, RGB8, BGR8, BayerRG8 and BayerRG12 on the emulator. Packed formats are unpacked, and RGB stands for BGR | `PixelFormat`'s choices. A colour camera has Mono8 to Mono12p, BayerRG8 to BayerRG12p, RGB8, BGR8 and three YCbCr; a mono camera the first five. Packed formats are unpacked, RGB stands for BGR, and YCbCr is left out | RGGB at 8, 12 in 16, or 16 bits |
| A format's `max_fps` | The rows': a frame takes 3,743 rows' time, in every mode at every depth | `ResultingFrameRate`† at the shortest exposure. The emulator has none, and its `ResultingFrameRateAbs` reads 100 whatever is set, so its driver gives `AcquisitionFrameRate`'s most | `AcquisitionFrameRate`'s most, read with the format set, at the shortest exposure: one frame's exposure and transfer | Its configuration's |
| A format's `exposure_ms` | `TUIDP_EXPOSURETM`, in ms, from one row's time in steps of a row's time. Its range is read once the mode and depth are set: at 8 bits, 0.0184 to 19,340 ms in mode 0, 0.0050 to 5,272 in mode 1 and 0.0039 to 4,136 in mode 2; at 16 bits, twice those | `ExposureTime` in µs, or `ExposureTimeAbs` on older cameras: 1 to 10,000,000 µs on the emulator, in every format. PylonC gives no increment for a float, so `step` is `None` | `ExposureTime` in µs: 1 to 10,000,000, in steps of 1 | Any, on the clock |
| `pixel_um` | 2.4 µm in mode 0 (the IMX183's), so 4.8 and 7.2 in modes 1 and 2 | `SensorPixelWidth`† where it is there, or else the model's data sheet. Absent on the emulator | As pylon. Absent on the simulator | Its configuration's |
| `binnings`, `binning_modes` | None beyond the modes | `BinningHorizontal` and `BinningVertical`; `BinningHorizontalMode` and `BinningVerticalMode`, `Sum` or `Average`. The emulator's binning changes nothing in its frames | Absent on the simulator: no binnings and no binning modes | None beyond the modes |
| `roi`: `RoiSteps` | `TUCAM_Cap_SetROI`: an x offset and a width that are even, and a y offset of any step, which shifts the pattern | `OffsetX`, `OffsetY`, `Width` and `Height`, with their increments: 1 each on the emulator | The same: 8 across and 2 down on a colour camera, with a least ROI of 8 × 2; 1 on a mono camera | The steps its sensor gives (P1.13) |
| `exposure_auto` | `TUIDC_ATEXPOSURE`: on or off, so `Off` and `Continuous`. On by default | `ExposureAuto`: `Off`, `Once`, `Continuous` | Absent on the simulator: `Off` alone | Off, Once and Continuous (P1.13) |
| `gain` | **`None`.** Its global gain, 0 to 240 in steps of 1, has no known factor, so it is a vendor feature ([Converting the units](#converting-the-units)) | `Gain` in dB, as a factor: 0 to 48 dB on the emulator | Absent on the simulator: `None` | A factor |
| `white_balance` | `TUIDP_CHNLGAIN`, channels 1 to 3, each 0 to 1,366, with 256 neutral | `BalanceRatioSelector`† and `BalanceRatio`† for each colour, on a colour camera only. Absent on the emulator | The same†. Absent on the simulator | The light's colour, on a Bayer sensor |
| `white_balance.auto` | Auto white balance, on or off. On by default | `BalanceWhiteAuto`†: `Off`, `Once`, `Continuous`. Absent on the emulator | The same†. Absent on the simulator | As `exposure_auto` |
| `frame_rate` | **None:** it runs at its rows' rate | `AcquisitionFrameRateEnable` and `AcquisitionFrameRate`. On by default on the emulator, from 0.01 to 5,000 Hz, and held to the rate asked | The same. Off by default; once on, the rate is writable from 0.1 Hz to the format's most, and held | Any, on the clock |
| `triggers` | `FreeRun` only | `FreeRun`; `Software` by `TriggerMode` `On`, `TriggerSource` `Software` and `TriggerSoftware`. Each trigger gives one frame | The same. `FrameStart` is the only selector, and `Software` the only source | Both |
| `stamps` | `Arrival`: TUCam stamps nothing | `Camera`, where the grab result's timestamp counts the camera's ticks. The emulator's is always 0, so `Arrival` there | `Camera`: VmbC's frame carries the camera's ticks, nanoseconds on the simulator | `Camera`: its frames' times are its clock's |

### Converting the units

- **TUCam's gain is in its own steps, 0 to 240,** and no factor for each step is known: Tetera's driver passed the steps through as the gain. The HAL's gain is a factor, as `FrameMeta`'s is.
  - Until each step's factor is measured on a flat field, TUCam's capabilities have `gain: None`. Its driver offers the steps as a vendor feature: an integer from 0 to 240, which may change while streaming. Its frames' gain is 1.
  - Once the factors are measured, the driver offers them as the HAL's gain, and the feature goes. The SDK cuts a gain set between two steps to the step below, so the driver rounds first, as the HAL does, and sets the step it chose.
- **The colours' gains, 0 to 1,366,** are the HAL's ratios times 256: 1 is 256, and the most is 5.34, in steps of 1/256.
- **GenICam's gain in dB** is 20·log₁₀ of the HAL's factor. The `Stepped`'s span is the factors of `Gain`'s minimum and maximum: 1 to about 251 for the emulator's 0 to 48 dB. Its increment in dB isn't one step in a factor, so its `step` is `None`, and the driver reads back what the camera applied.
- **GenICam's exposure in µs** is the HAL's in ms times 1,000.

## The configuration

`configure` checks a `CameraConfig` with `CameraCapabilities::check`, rounds it with `rounded`, then sets each value. It reads back what the camera applied.

| `CameraConfig` | TUCam | pylon and Vimba X | Simulator |
|---|---|---|---|
| `mode`, `format` | `TUIDC_RESOLUTION` and `TUIDC_BITOFDEPTH`. A change of either takes about 160 ms. It keeps the exposure, rounded to the new rows, and the gain, and turns the ROI off, so the driver sets the ROI again | `PixelFormat`, set while not grabbing: Vimba X refuses it while grabbing, with `InvalidAccess` | Its sensor |
| `binning`, `binning_mode` | Only through the modes | `BinningHorizontal` and `BinningVertical`, set before the ROI; `BinningHorizontalMode` and `BinningVerticalMode` while binned. Vimba X's simulated cameras have none | Its modes |
| `roi` | `TUCAM_Cap_SetROI`, before a capture. A change of mode turns it off. It doesn't raise the rate: only the data shrinks | `Width`, `Height`, `OffsetX` and `OffsetY`, in the order that keeps each within its range: an offset's most is what the size leaves. On Vimba X's simulator, a quarter ROI raised the rate, as it carries a quarter of the data | A crop of the sensor |
| `exposure` | `TUIDP_EXPOSURETM`, in ms. The SDK rounds to the nearest row, as `rounded` does | `ExposureTime`, in µs | On the clock |
| `exposure_auto` | `TUIDC_ATEXPOSURE`. Turned off, the SDK leaves the gain at 0 and the exposure at its least, so the driver sets both after it | `ExposureAuto`, where the camera has it | Settles on its scene |
| `gain` | `None`, while its steps' factors aren't known | `Gain`, in dB. `None` on a camera without one, as on Vimba X's simulated cameras | Scales the signal and its noise |
| `white_balance`, `white_balance_auto` | `TUIDP_CHNLGAIN` 1 to 3; auto white balance | `BalanceRatio` for each colour, and `BalanceWhiteAuto`, where the camera has them | The colours' gains |
| `frame_rate` | `None`, always | `AcquisitionFrameRate`, with `AcquisitionFrameRateEnable` on | Paces its frames |
| `trigger` | `FreeRun`, always | `TriggerMode` `Off`, or `On` with `TriggerSource` `Software` | Both |

`same_stream` decides what may change while streaming: the exposure, gain, white balance, frame rate and automatic settings. The mode, format, binning, the binning's mode while binned, ROI and trigger need the stream stopped, or the call is Busy.

- **TUCam:** Tetera's notes don't record whether it takes a new exposure or gain while capturing. P2.01 checks it on the camera. Where it can't, the driver stops and starts the capture itself, at 0.5 to 0.6 s, and the suite still holds.
- **GenICam** cameras lock their `PixelFormat`, `Width`, `Height` and binning while grabbing, and leave the exposure, gain and balance writable. The HAL's line falls where theirs does. While grabbing, Vimba X's simulator took a new `ExposureTime`, and refused a new `PixelFormat` or `Width`.

## The methods

| `Camera` | TUCam | pylon | Vimba X | Simulator |
|---|---|---|---|---|
| `capabilities` | Read at open, after setting each mode and depth in turn. Each format's exposures and rate hang on both, and on the link, which the SDK measures at each open | Each feature's range and increment, read at open, with each format set in turn for its rate. Read again the same way once a vendor feature changes, at once while stopped or as the stream stops, and the configuration fitted to it (ADR-0038) | The same. On the Alvium, `DeviceLinkThroughputLimit` changes every format's exposures and rate, and the camera takes it only while stopped (P2.26) | Its configuration |
| `config` | The values it applied and read back | The same | The same | Its own |
| `configure` | As in [The configuration](#the-configuration). The SDK keeps the last settings in a profile and puts them back at open, so the driver sets every value at open | Each feature by name, with PylonC's typed calls. pylon writes a number as text in forms of its own, such as `0.000e+00` or `1`, which the typed calls avoid. While streaming, a change reaches the frames whose exposure begins after it returns, and the frame then being exposed may have either (ADR-0038) | Each feature by name, by its type. While streaming, as pylon's: on the Alvium, a new exposure missed the frame being exposed, and a new gain, applied at readout, reached it when it landed during the exposure (P2.26) | Its own |
| `start(sink)` | `TUCAM_Buf_Alloc` and `TUCAM_Cap_Start`, which take 0.5 to 0.6 s. A thread waits with `TUCAM_Buf_WaitForFrame`, and copies each frame into the driver's pool | `AcquisitionMode` `Continuous`, which the driver sets, as the emulator's default is `SingleFrame`. A stream grabber with its own buffers, each copied into the pool, rows unpadded | `AcquisitionMode` `Continuous`. Frames announced and queued, each copied into the pool in the frame callback and queued again. VmbC pads no row | A thread on the clock |
| `stop` | `TUCAM_Buf_AbortWait` (`TUCAM_Buf_WaitForFrame` ignores its timeout), then the thread ends, then `TUCAM_Cap_Stop` and the buffers released: 70 ms during a 3 s exposure | `AcquisitionStop`, the grabber's buffers flushed, the thread joined | `AcquisitionStop`, then `VmbCaptureEnd`, which waits for the frame callback in progress, then the queue flushed and the frames revoked | Cancels its thread's wait and joins it |
| `snap(timeout, cancel)` | A capture of one frame, its wait aborted on the timeout or the cancel: the SDK keeps no timeout itself | `AcquisitionMode` `SingleFrame`, or one software trigger | One software trigger, whose frame comes two frames' time later on the simulator | One frame on the clock |
| `trigger` | **None** | `TriggerSoftware` | `TriggerSoftware` | A frame now |
| `wait(timeout, cancel)` | Waits for auto exposure or white balance, run once, to settle. TUCam has only on and off, so the driver judges settled from the values it reads | Waits for `ExposureAuto` and `BalanceWhiteAuto` to read `Off` again. The emulator's never does, so the timeout matters | As pylon, on a camera with automatic settings. The simulator has none, so nothing to wait for | Settles after a few frames |
| `features` | Tucsen's processing: brightness, sharpness (0 to 160), gamma (64 to 255), contrast (0 to 63), levels, saturation, hue, colour temperature, the flips, negative and HDR. And the global gain's steps | Every feature in the node map that the HAL doesn't model, with its type and range. What the camera keeps through its power is read-only, and its commands never run: the core's list, `tetera_genicam::kept` (ADR-0038) | The same. Each simulated camera has the same 68 features, whatever its preset. The Alvium keeps `DeviceUserID`, `UserSetDefault` and `CorrectionSetDefault` (P2.26) | Its faults' settings, as the fake's |
| `feature`, `set_feature` | `TUCAM_Prop_GetValue`, `TUCAM_Prop_SetValue`, `TUCAM_Capa_GetValue`, `TUCAM_Capa_SetValue` | The feature by its type, checked by `Feature::check` first | The same | Its own |
| `subscribe` | The driver's events | The same | The same | Its own |

### A frame's metadata

`FrameMeta`'s `exposure_start` is when the exposure began, on the HAL's clock. `CameraCapabilities::stamps` says where it came from.

- **TUCam stamps nothing,** so its stamps are `Arrival`: the driver takes the time a frame came, less the frame's time.
- **GenICam** cameras give a frame's timestamp in the camera's ticks. pylon's grab result and VmbC's frame each carry one, and `ChunkTimestamp` is among Vimba X's chunks, not yet tried. A driver maps the ticks to the clock once, at start, and keeps the camera's spacing: `Camera`. So its times drift as the camera's clock does: about 40 ppm on the Alvium, 144 ms an hour (P2.26, ADR-0038).
  - **The ticks' rate** is `GevTimestampTickFrequency`'s, where the camera has it. Neither simulator has it.
  - **Vimba X's simulator** ticks in nanoseconds: the ticks between frames match their intervals.
  - **pylon's emulator** stamps every frame 0, so its driver falls back to `Arrival`, as TUCam's does.

`seq` and `dropped_before` count frames the camera numbered. A gap in TUCam's numbers, in pylon's block IDs or in VmbC's frame IDs becomes `dropped_before`. Neither simulator skipped one.

## The events

| `CameraEvent` | TUCam | pylon and Vimba X | Simulator |
|---|---|---|---|
| `Configured`, `FeatureSet` | After each `configure` and `set_feature` | The same, and `Configured` again once what the camera can do was read again and it, or the configuration, changed (ADR-0038) | The same |
| `Settled` | When the driver judges the run settled | When the automatic feature reads `Off` | After its frames |
| `Started`, `Stopped` | Around the capture | Around the grab | Around its thread |
| `Dropped` | `Missed`: a gap in the frames' numbers. `Broken`: a frame with missing green sites, as mode 1 at 8 bits gives. `NoBuffer`: the pool full | `Broken`: a buffer the grabber marked failed or incomplete, which pylon's emulator makes on request, with `ForceFailedBuffer`. `Missed`: a skipped block ID or frame ID. `NoBuffer`: the pool full | Its fault, or the pool full |
| `Disconnected`, `Reconnected` | **The SDK says nothing:** a wait holds until aborted, and every call answers as if the camera were there. The driver's watchdog on the frames says so, then closes and re-initialises the SDK to open it again | pylon's removal callback, or the same watchdog, as microscope's did (5 s). The emulator's `FirePnPCallback` runs the callback, but the camera stays. Vimba X's simulator can't unplug a camera, so its driver's watchdog is tested only on a real one | Its fault |
| `Error` | A stall that only a power cycle cures, after the watchdog | A failed grab | Its fault |

## The gaps

Each gap, and how it closes. P0.14 changed the HAL for gaps 4, 12, 13 and 14 (ADR-0008, [What P0.14 changed](../adr/0008-the-hardware-abstraction-layer-its-shared-rules-and-the-camera.md#what-p014-changed)), and P2.27 its docs for gaps 19 to 21 ([ADR-0038](../adr/0038-the-cameras-contract-as-a-real-camera-keeps-it.md)). The rest close without a change to it.

1. **TUCam has no trigger.** `triggers` is `[FreeRun]`, and `trigger` is InvalidArgument, as for any camera that lacks one.
2. **TUCam has no frame-rate control.** `frame_rate` is `None`, and a configuration with one is refused, naming it.
3. **TUCam has no automatic run Once.** Its auto exposure and auto white balance are on or off. Two ways close the gap:
   - the driver offers only `Continuous`;
   - or the driver turns the feature on, waits for its values to hold over a few frames, and turns it off.

   P2.01 chooses between them on the camera; the HAL needs no change either way. The MIChrome 20's shape in the suite offers `Off` and `Continuous`.
4. **TUCam's gain isn't a factor,** and GenICam's is in dB. GenICam's converts exactly; TUCam's needs each step's factor, which isn't measured. **P0.14 decided:**
   - the HAL's gain stays a factor, and a camera may have none, with `gain: None`;
   - TUCam's steps are a vendor feature until their factors are measured on a flat field, in P2.01, and then they become the HAL's gain.

   A gain in each camera's own units, with its capabilities saying which, was rejected: a frame's gain would mean nothing without its camera.
5. **TUCam stamps no frame,** so its `exposure_start` is reckoned from when the frame came, to within the jitter of its arrival. Its `stamps` is `Arrival`.
6. **TUCam's ROI doesn't raise the rate.** Its `max_fps` stays the mode's, which the HAL allows: `max_fps` is the most, not a promise.
7. **TUCam has no model or serial text.** It is named by its USB ids and serial.
8. **TUCam doesn't say it was unplugged.** Every driver needs the watchdog. The HAL's events don't change, but the driver's start needs a timeout of its own.
9. **GenICam's other trigger sources** (`Line1` and the rest) aren't modelled: the HAL's `Trigger` is `FreeRun` or `Software`. A hardware trigger, when one is needed, is a vendor feature until a later ADR adds it.
10. **GenICam's chunk data, sequencers and user sets** aren't modelled. They are vendor features, or nothing.
11. **pylon's emulator never finishes its automatic exposure.** `wait`'s timeout is the answer, and the driver turns the run off when it ends.
12. **TUCam's exposures hang on the mode and the depth,** as a row's time is both their least and their step. **Closed by P0.14:** each `ModeFormat` has its own `exposure_ms`. A GenICam camera whose range also hangs on its binning is what remains. Its driver can give each binning a mode of its own, or M2 amends the HAL.
13. **pylon's binning has a mode,** `Sum` or `Average`, and the two differ fourfold at 2 × 2. **Closed by P0.14:** `binning_modes` and `CameraConfig::binning_mode`.
14. **Timestamps without a rate, or without a value.** pylon's emulator stamps every frame 0, and Vimba X's simulator ticks at a rate no feature gives. **Closed by P0.14:** `stamps` says whether a frame's times are the camera's or its arrival's. A driver maps the camera's ticks where it knows their rate, and otherwise takes the arrival.
15. **Packed formats** (Mono12p, BayerRG12p and the rest) carry 10 or 12 bits a pixel without padding, where core's `PixelFormat` has 16-bit words only. The format the HAL names is the one that reaches the sink, so the driver unpacks them. That keeps the link's saving: on Vimba X's simulator, Mono12p ran at 9.90 fps and Mono12 at 8.24.
16. **BGR and YCbCr formats,** which pylon and Vimba X offer beside RGB8. The driver offers RGB8 and leaves the others out.
17. **A second open in one process.** pylon opens a camera that the process already holds, and the second open breaks the first's grab. Vimba X refuses it, with `InUse`. Whatever its SDK does, each driver refuses a second open of a camera it holds. The HAL has no open: opening is the driver's.
18. **A simulated camera's timing isn't a camera's.** pylon's emulator takes no time to expose, and Vimba X's simulator sends a frame only once it is exposed. The suite asks only what the trait promises, so it holds on both. A driver's own tests of timing need a camera.
19. **The frame in flight as a live change lands.** On the Alvium, a new exposure missed the frame being exposed, which the core labelled with it, and a new gain reached that frame when it landed during the exposure. **Closed by P2.27:** a change reaches the frames whose exposure begins after `configure` returns, and the frame in flight may have either setting, labelled either. A 1.x labels the exposure from the camera's `ChunkExposureTime`.
20. **A vendor feature that changes the capabilities.** On the Alvium, the link's throughput limit changes every format's exposures and fastest rate. **Closed by P2.27:** a client that keeps the capabilities reads them again after `FeatureSet`, and the core reads them again, as at open.
21. **Settings the camera keeps through its power,** as the user set it loads and its own name. **Closed by P2.27:** the core offers them read-only, and the drivers refuse them and the commands that write the camera's memory, by the core's list.

## What waits for the MIChrome 20

The MIChrome 20 isn't attached, so P0.04 waits for it, by the owner's word on 2026-12-21. Until then, TUCam's column is Tetera's measurements at `407aeb6`, taken in WSL on the instrument PC, and these checks wait:

- **P0.04,** on this laptop: each mode's rate at 8 and 16 bits, raw; the link's rate and the readout the SDK chooses for it, which scale every exposure's range; the SDK's files, its exports and its profile.
- **P2.01,** the driver's capabilities on the camera:
  - each mode's and depth's exposures, as `capabilities` reads them;
  - whether it takes a new exposure, white balance or global gain while capturing;
  - each global-gain step's factor, on a flat field (gap 4);
  - how its automatic settings settle (gap 3).
- **P2.02,** the driver's streaming:
  - what an unplugged camera does on Windows, for the watchdog (gap 8);
  - mode 1's broken frames at 8 bits;
  - its frames' arrival jitter, which bounds `exposure_start` (gap 5).

What they find reaches the HAL at M2's kickoff, P2.00, or later under plan §7.5.

## Checked against

- **TUCam:** Tetera's `docs/hardware.md` at `407aeb6`, measured on the MIChrome 20. Not yet on this laptop: [What waits for the MIChrome 20](#what-waits-for-the-michrome-20).
- **pylon:** P0.05's spike on pylon 26.11.2's emulator ([basler.md](../hardware/basler.md)), and microscope's P07 notes and `sdk_camera.rs`.
- **Vimba X:** P0.05's spike on Vimba X 2026-4's camera simulator ([allied-vision.md](../hardware/allied-vision.md)); and P2.26 on the Alvium 1800 U-507m, a real camera ([allied-vision.md](../hardware/allied-vision.md#the-alvium-1800-u-507m)), whose findings P2.27 took into the HAL's docs.
- **The HAL's own check of each column:** its shape in the suite, `crates/tetera-hal/tests/camera_shapes.rs` (P0.14).
