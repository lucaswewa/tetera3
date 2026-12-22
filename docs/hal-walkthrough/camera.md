# The camera, walked through

The HAL's `Camera` (`crates/tetera-hal/src/camera.rs`, ADR-0008), mapped to the four cameras that implement it. Each setting and each method gets a row. Each gap is named, under [The gaps](#the-gaps).

- **Tucsen MIChrome 20, on TUCam** (`tetera-tucsen`, M2). From Tetera's `docs/hardware.md` at `407aeb6`, measured on the camera.
- **Basler, on pylon** (`tetera-pylon`, M2). Tested on pylon's camera emulator.
- **Allied Vision, on Vimba X** (`tetera-vimba`, M2). Tested on Vimba X's camera simulator.
- **The simulator** (`tetera-sim-camera`, P1.13).

Basler and Allied Vision are both GenICam cameras. They share a feature's name, as GenICam's Standard Features Naming Convention (SFNC) gives it, and `GenicamSdk` (plan §5) reads and writes each feature as text.

**Where the names come from.** The names in the pylon column come from microscope's P07 notes and its `sdk_camera.rs`, which ran on pylon's emulator. A name marked † is SFNC's name, not yet seen on either SDK. microscope only loaded Vimba X and counted its cameras (its P03b), so every Vimba X name is SFNC's.

P0.05's tables of each simulated camera's features weren't merged when this was written. **P0.14 checks the pylon and Vimba X columns against them,** and folds into the HAL what they show.

## The capabilities

| `CameraCapabilities` | TUCam | pylon | Vimba X | Simulator |
|---|---|---|---|---|
| `model`, `serial` | No texts: `TUCAM_Dev_GetInfo` gives none, `TUIDI_CAMERA_MODEL` included. The driver names the camera by its USB ids, and its serial by the USB serial (`KCLH10224240`) | `DeviceModelName`, `DeviceSerialNumber`; the emulator lists as `0815-0000`, "Emulation" | `DeviceModelName`†, `DeviceSerialNumber`† | Its configuration's |
| `modes` | `TUIDC_RESOLUTION` 0 to 2: 5472 × 3648, 2736 × 1824 and 1824 × 1216. Modes 1 and 2 are `Binned`: they see mode 0's whole field | One `Full` mode, `WidthMax` × `HeightMax`†. Binning is the `binnings` below, not a mode | As pylon | A full mode and binned modes, by its configuration |
| `formats`, `max_fps` | `TUIDC_BITOFDEPTH` 8 or 16 gives `Bayer8` or `Bayer16` RGGB with 16 significant bits. The fastest rate is the rows': a frame takes 3,743 rows' time in every mode | `PixelFormat`'s choices, such as `Mono8` and `BayerRG12`; the emulator gives `Mono8`. The rate is `ResultingFrameRate`† at the shortest exposure | `PixelFormat`'s choices†; `AcquisitionFrameRate`'s most† | RGGB at 8, 12 in 16, or 16 bits |
| `pixel_um` | 2.4 µm in mode 0 (the IMX183's), so 4.8 and 7.2 in modes 1 and 2 | `SensorPixelWidth`† where it is there, or the model's data sheet | As pylon | Its configuration's |
| `binnings` | None beyond the modes | `BinningHorizontal`, `BinningVertical` | `BinningHorizontal`†, `BinningVertical`† | None beyond the modes |
| `roi`: `RoiSteps` | `TUCAM_Cap_SetROI`: an x offset and a width that are even, a y offset of any step, which shifts the pattern | `OffsetX`, `OffsetY`, `Width`, `Height`†, with their increments | As pylon† | The steps its sensor gives (P1.13) |
| `exposure_ms` | `TUIDP_EXPOSURETM`, in ms, in steps of a row's time. Its range is read once the mode and depth are set: 0.0184 to 19,340 ms in mode 0 at 8 bits | `ExposureTime` in µs, or `ExposureTimeAbs` on older cameras; its increment where it has one | `ExposureTime`† in µs | Any, on the clock |
| `exposure_auto` | `TUIDC_ATEXPOSURE`: on or off. On by default | `ExposureAuto`: `Off`, `Once`, `Continuous` | `ExposureAuto`†, the same | Off, Once and Continuous (P1.13) |
| `gain` | Global gain 0 to 240, in steps of 1, cut to the step below | `Gain` in dB | `Gain`† in dB | A factor |
| `white_balance` | `TUIDP_CHNLGAIN`, channels 1 to 3, each 0 to 1,366, with 256 neutral | `BalanceRatioSelector`† and `BalanceRatio`† for each colour; on a colour camera only | As pylon† | The light's colour, on a Bayer sensor |
| `white_balance.auto` | Auto white balance, on or off; on by default | `BalanceWhiteAuto`: `Off`, `Once`, `Continuous` | `BalanceWhiteAuto`† | As `exposure_auto` |
| `frame_rate` | **None:** it runs at its rows' rate | `AcquisitionFrameRateEnable`† and `AcquisitionFrameRate`† | The same† | Any, on the clock |
| `triggers` | `FreeRun` only | `FreeRun`; `Software` by `TriggerMode` `On`, `TriggerSource` `Software`† and `TriggerSoftware`† | The same† | Both |

### Converting the units

- **TUCam's gain is in its own steps, 0 to 240,** and no factor for each step is known: Tetera's driver passed the steps through as the gain. The HAL's gain is a factor, as `FrameMeta`'s is, so the driver needs a step's factor, measured on a flat field. A gain set between two steps is cut to the step below, so the driver rounds first, as the HAL does, and sets the step it chose.
- **The colours' gains, 0 to 1,366,** are the HAL's ratios times 256: 1 is 256, and the most is 5.34.
- **GenICam's gain in dB** is 20·log₁₀ of the HAL's factor. The `Stepped`'s span is the factors of `Gain`'s minimum and maximum. Its increment in dB isn't one step in a factor, so its `step` is `None`, and the driver reads back what the camera applied.

## The configuration

`configure` checks a `CameraConfig` with `CameraCapabilities::check`, rounds it with `rounded`, then sets each value. It reads back what the camera applied.

| `CameraConfig` | TUCam | pylon and Vimba X | Simulator |
|---|---|---|---|
| `mode`, `format` | `TUIDC_RESOLUTION` and `TUIDC_BITOFDEPTH`. A change of either takes about 160 ms, keeps the exposure (rounded to the new rows) and the gain, and turns the ROI off, so the driver sets the ROI again | `PixelFormat`; set while not grabbing | Its sensor |
| `binning` | Only through the modes | `BinningHorizontal`, `BinningVertical`, set before the ROI | Its modes |
| `roi` | `TUCAM_Cap_SetROI`, before a capture. A change of mode turns it off. It doesn't raise the rate: only the data shrinks | `Width`, `Height`, `OffsetX`, `OffsetY`†, in the order that keeps each within its range | A crop of the sensor |
| `exposure` | `TUIDP_EXPOSURETM`, in ms; the SDK rounds to the nearest row, as `rounded` does | `ExposureTime` | On the clock |
| `exposure_auto` | `TUIDC_ATEXPOSURE`. Turned off, the SDK leaves the gain at 0 and the exposure at its least, so the driver sets both after it | `ExposureAuto` | Settles on its scene |
| `gain` | Global gain, through the curve | `Gain`, in dB | Scales the signal and its noise |
| `white_balance`, `white_balance_auto` | `TUIDP_CHNLGAIN` 1 to 3; auto white balance | `BalanceRatio` per colour; `BalanceWhiteAuto` | The colours' gains |
| `frame_rate` | `None`, always | `AcquisitionFrameRate`, enabled | Paces its frames |
| `trigger` | `FreeRun`, always | `TriggerMode` `Off`, or `On` with `TriggerSource` `Software` | Both |

`same_stream` decides what may change while streaming: the exposure, gain, white balance, frame rate and automatic settings. The mode, format, binning, ROI and trigger need the stream stopped, or the call is Busy.

- **TUCam:** Tetera's notes don't record whether it takes a new exposure or gain while capturing. M2 checks it on the camera. Where it can't, the driver stops and starts the capture itself, at 0.5 to 0.6 s, and the suite still holds.
- **GenICam** cameras lock their `PixelFormat`, `Width`, `Height` and binning while grabbing, and leave the exposure, gain and balance writable. The HAL's line falls where theirs does.

## The methods

| `Camera` | TUCam | pylon | Vimba X | Simulator |
|---|---|---|---|---|
| `capabilities` | Read at open, after setting each mode and depth in turn, since the ranges hang on both | Each feature's range and increment, read at open | The same | Its configuration |
| `config` | The values it applied and read back | The same | The same | Its own |
| `configure` | As in [The configuration](#the-configuration). The SDK keeps the last settings in a profile and puts them back at open, so the driver sets every value at open | Each feature, by name, as text | The same | Its own |
| `start(sink)` | `TUCAM_Buf_Alloc` and `TUCAM_Cap_Start`, which take 0.5 to 0.6 s; a thread waits with `TUCAM_Buf_WaitForFrame` and copies each frame into the driver's pool | `AcquisitionMode` `Continuous`; a stream grabber with its own buffers, copied into the pool, rows unpadded | A frame callback, its frames copied into the pool | A thread on the clock |
| `stop` | `TUCAM_Buf_AbortWait` (`TUCAM_Buf_WaitForFrame` ignores its timeout), then the thread ends, then `TUCAM_Cap_Stop` and the buffers released; 70 ms during a 3 s exposure | `AcquisitionStop`, the grabber's buffers flushed, the thread joined | `AcquisitionStop`†, the frame callback ended | Cancels its thread's wait and joins it |
| `snap(timeout, cancel)` | A capture of one frame, its wait aborted on the timeout or the cancel: the SDK keeps no timeout itself | `AcquisitionMode` `SingleFrame`, or one software trigger | A software trigger† | One frame on the clock |
| `trigger` | **None** | `TriggerSoftware`† | `TriggerSoftware`† | A frame now |
| `wait(timeout, cancel)` | Waits for auto exposure or white balance, run once, to settle; the driver judges settled from the values it reads, since TUCam has only on and off | Waits for `ExposureAuto` and `BalanceWhiteAuto` to read `Off` again. The emulator's never does, so the timeout matters | The same† | Settles after a few frames |
| `features` | Tucsen's processing: brightness, sharpness (0 to 160), gamma (64 to 255), contrast (0 to 63), levels, saturation, hue, colour temperature, the flips, negative, HDR | Every feature `GenicamSdk` lists that the HAL doesn't model, with its type and range from the node map | The same | Its faults' settings, as the fake's |
| `feature`, `set_feature` | `TUCAM_Prop_GetValue`, `TUCAM_Prop_SetValue`, `TUCAM_Capa_GetValue`, `TUCAM_Capa_SetValue` | The feature as text, checked by `Feature::check` first | The same | Its own |
| `subscribe` | The driver's events | The same | The same | Its own |

### A frame's metadata

`FrameMeta`'s `exposure_start` is when the exposure began on the HAL's clock.

- **TUCam stamps nothing.** The driver takes the time a frame came, less the frame's time.
- **GenICam** cameras give a frame's timestamp in the camera's ticks (`ChunkTimestamp`†, or the buffer's). A driver maps the ticks to the clock once, at start, and keeps the camera's spacing.

`seq` and `dropped_before` count frames the camera numbered, so a gap in TUCam's numbers, or in GenICam's `FrameID`†, becomes `dropped_before`.

## The events

| `CameraEvent` | TUCam | pylon and Vimba X | Simulator |
|---|---|---|---|
| `Configured`, `FeatureSet` | After each `configure` and `set_feature` | The same | The same |
| `Settled` | When the driver judges the run settled | When the automatic feature reads `Off` | After its frames |
| `Started`, `Stopped` | Around the capture | Around the grab | Around its thread |
| `Dropped` | A gap in the frames' numbers (`Missed`). A frame with missing green sites, as mode 1 at 8 bits gives (`Broken`). The pool full (`NoBuffer`) | A buffer the grabber marked incomplete (`Broken`), a skipped `FrameID` (`Missed`), the pool full | Its fault, or the pool full |
| `Disconnected`, `Reconnected` | **The SDK says nothing:** a wait holds until aborted, and every call answers as if the camera were there. The driver's watchdog on the frames says so, then closes and re-initialises the SDK to open it again | Pylon's removal callback, or the same watchdog, as microscope's did (5 s) | The watchdog | Its fault |
| `Error` | A stall that only a power cycle cures, after the watchdog | A failed grab | Its fault |

## The gaps

1. **TUCam has no trigger.** `triggers` is `[FreeRun]`, and `trigger` is InvalidArgument, as for any camera that lacks one.
2. **TUCam has no frame-rate control.** `frame_rate` is `None`, and a configuration with one is refused, naming it.
3. **TUCam has no automatic run Once.** Its auto exposure and auto white balance are on or off. Two ways close the gap:
   - the driver offers only `Continuous`;
   - or the driver turns the feature on, waits for its values to hold over a few frames, and turns it off.

   M2 chooses between them on the camera; the HAL needs no change either way.
4. **TUCam's gain isn't a factor,** and GenICam's is in dB. GenICam's converts exactly. TUCam's needs each step's factor, which isn't measured, as [Converting the units](#converting-the-units) says. Two ways close the gap:
   - measure the factors on the camera in M2;
   - or let a camera's gain be in its own units, saying which in its capabilities.

   **P0.14 decides,** since the second changes the contract.
5. **TUCam stamps no frame,** so its `exposure_start` is reckoned from when the frame came, to within the jitter of the frame's arrival.
6. **TUCam's ROI doesn't raise the rate.** Its `max_fps` stays the mode's, which the HAL allows: `max_fps` is the most, not a promise.
7. **TUCam has no model or serial text.** It is named by its USB ids and serial.
8. **TUCam doesn't say it was unplugged.** Every driver needs the watchdog. The HAL's events don't change, but the driver's start needs a timeout of its own.
9. **GenICam's other trigger sources** (`Line1` and the rest) aren't modelled: the HAL's `Trigger` is `FreeRun` or `Software`. A hardware trigger, when one is needed, is a vendor feature until a later ADR adds it.
10. **GenICam's chunk data, sequencers and user sets** aren't modelled. They are vendor features, or nothing.
11. **pylon's emulator never finishes its automatic exposure.** `wait`'s timeout is the answer, and the driver turns the run off when it ends.

## Checked against

- **TUCam:** Tetera's `docs/hardware.md` at `407aeb6`, measured on the MIChrome 20.
- **pylon:** microscope's P07 notes and its `sdk_camera.rs`, on pylon 26.09.2's emulator.
- **Vimba X:** SFNC's names only; microscope loaded Vimba X 2026-3 and counted 3 cameras, nothing more.
- **Still to do:** P0.05's tables, when merged, and P0.14's check of this page against them.
