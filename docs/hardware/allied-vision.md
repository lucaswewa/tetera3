# Allied Vision cameras, through Vimba X

What Vimba X and its Camera Simulator were measured to do on the laptop, by P0.05's spike, [`spikes/genicam-probe`](../../spikes/genicam-probe/README.md), on 2026-12-21. No Allied Vision camera was attached then, and every figure is the simulator's but those under [The Alvium 1800 U-507m](#the-alvium-1800-u-507m): a real camera, attached from 2026-12-27 and measured by P2.26, with what differs from the simulator. The spike's notes are [notes/P0.05.md](../notes/P0.05.md), and P2.26's [notes/P2.26.md](../notes/P2.26.md); [basler.md](basler.md) is the same for pylon.

## The SDK on the laptop

| | |
|---|---|
| Vimba X | 2026-4, by its documentation |
| C library | `C:\Program Files\Allied Vision\Vimba X\api\bin\VmbC.dll`: API 1.3.2 by `VmbVersionQuery`, file version 1.3.2.11274 |
| Camera Simulator TL | `VimbaCameraSimulatorTL.cti`, 1.0.1, in `C:\Program Files\Allied Vision\Vimba X\cti` |

VmbC loads five transport layers, from the `cti` folder: AVT GigE RDMA TL 2.5.9.3369, Camera Simulator TL 1.0.1, AVT CL Config GenTL Producer 2.0.0.51367165, AVT GigE Transport Layer 1.12.0 and AVT USB Transport Layer 1.7.1.0.

**What Vimba X's installer set,** for the machine; the user's environment has none of it:

| Variable | Value |
|---|---|
| `VIMBA_X_HOME` | `C:\Program Files\Allied Vision\Vimba X` |
| `GENICAM_GENTL64_PATH` | `C:\Program Files\Allied Vision\Vimba X\cti`, before pylon's folder |

Vimba X isn't on `PATH`. As installed, VmbC doesn't read `GENICAM_GENTL64_PATH`: its configuration, `VmbC.xml` beside the DLL, names the `cti` folder, which takes the variable's place, and its rules admit the transport layers of Allied Vision and of the three other vendors it names, and no others. So pylon's transport layers, on the same variable, aren't loaded. In a bare environment VmbC loaded the same five.

## Loading

The probe looks for `VmbC.dll` in this order, and loads the first it finds by its full path, with `LOAD_WITH_ALTERED_SEARCH_PATH`:

1. `TETERA_VIMBA_LIBRARY`, the DLL's path. When it's set, it's the only place looked.
2. `api\bin` in the folder `VIMBA_X_HOME` names.
3. `%ProgramFiles%\Allied Vision\Vimba X\api\bin`.
4. Each absolute folder on `PATH`, in order, as for pylon.

**None of the variables is needed** where Vimba X is installed in its default folder: started with only `ProgramFiles` set, the probe found it at step 3. When it isn't found:

> Vimba X isn't installed: VmbC.dll isn't at C:\nowhere\Vimba X\api\bin\VmbC.dll (VIMBA_X_HOME), nor at C:\nowhere\Allied Vision\Vimba X\api\bin\VmbC.dll (ProgramFiles), nor in any of the 3 folders on PATH. Install it from https://www.alliedvision.com/en/products/software/vimba-x-sdk/, or set TETERA_VIMBA_LIBRARY to the DLL's path

**One session a process.** `VmbStartup` starts VmbC, from `VmbC.xml` or from a transport layer's file or folder given to it, and `VmbShutdown` ends it and frees what it holds. Vimba X's release notes advise one session in a process's life, as starting and stopping it often can make cameras fail to open. The spike starts one session and shares it, and refuses a second with a different transport layer.

## Turning the simulator on

**It is on as installed.** By default VmbC loads the transport layers `VmbC.xml` activates, and Vimba X's installer activates its own, the Camera Simulator TL among them. The SDK manual's section on activating transport layers describes two ways to change that: edit `VmbC.xml`, whose edits an uninstall deletes; or give `VmbStartup` a transport layer's file or folder, which takes the place of the file's paths. The probe's `--tl` does the second.

When VmbC hasn't loaded the simulator, the probe says how to load it. Started with the USB transport layer alone:

> Vimba X's simulated cameras are off: VmbC loaded no Camera Simulator TL (it loaded AVT USB Transport Layer). Add C:\Program Files\Allied Vision\Vimba X\cti to the CtiPaths in C:\Program Files\Allied Vision\Vimba X\api\bin\VmbC.xml, as its installer does, with a TlRule that allows the vendor AVT; or start Vimba X with the simulator's own file, C:\Program Files\Allied Vision\Vimba X\cti\VimbaCameraSimulatorTL.cti

**Its cameras** are set in `VimbaCameraSimulatorTL.xml`, beside the transport layer. As installed it makes three:

| Id | Model | Serial | Preset | Size | Colour |
|---|---|---|---|---|---|
| `DEV_Cam1` | Camera Simulator (G1-030_VSWIR) | 0D512 | G1-030_VSWIR | 656 × 520 | mono |
| `DEV_Cam2` | Camera Simulator (G1-510c) | 02775 | G1-510c | 2464 × 2064 | colour |
| `DEV_Cam3` | Camera Simulator | 0D4A9 | none | 1024 × 768 | colour |

**The models it offers** are the presets in `VimbaCameraSimulatorTLPresets.json`: 75 models named for Allied Vision's Alvium G1 and G5 cameras, 41 mono and 34 colour; the 41 G1 models on a link of 125 MB/s, the 34 G5 on one of 1.25 GB/s; from 656 × 520, the G1-030_VSWIR, to 5328 × 4608, the G1-2460 and G5-2460. A preset gives a size, the link's speed, a throughput limit, and mono or colour; nothing else. A camera without one is a 1024 × 768 colour camera. Its manual says that more models can be added to the presets, a colour one only with a width divisible by 2 and a height by 8; that the simulated cameras' features aren't the real models'; and that their timing isn't a real camera's.

## The simulated cameras' features

The three have the same 68 features; their values and ranges differ with their presets. A name a camera hasn't is absent.

### `DEV_Cam2`: G1-510c, colour

| Feature | Type | Access | Value | Range or choices |
|---|---|---|---|---|
| `DeviceVendorName` | string | RO | Allied Vision |  |
| `DeviceModelName` | string | RO | Camera Simulator (G1-510c) |  |
| `DeviceSerialNumber` | string | RO | 02775 |  |
| `DeviceFirmwareVersion` | absent | | | |
| `SensorWidth` | integer | RO | 2464 | 0 to 4294967295, step 1 |
| `SensorHeight` | integer | RO | 2064 | 0 to 4294967295, step 1 |
| `WidthMax` | integer | RO | 2464 | 0 to 4294967295, step 1 |
| `HeightMax` | integer | RO | 2064 | 0 to 4294967295, step 1 |
| `SensorPixelWidth` | absent | | | |
| `SensorPixelHeight` | absent | | | |
| `Width` | integer | RW | 2464 | 8 to 2464, step 8 |
| `Height` | integer | RW | 2064 | 2 to 2064, step 2 |
| `OffsetX` | integer | RW | 0 | 0 to 0, step 8 |
| `OffsetY` | integer | RW | 0 | 0 to 0, step 2 |
| `PixelFormat` | enumeration | RW | RGB8 | Mono8, Mono10, Mono12, Mono10p, Mono12p, BayerRG8, BayerRG10, BayerRG10p, BayerRG12, BayerRG12p, RGB8, BGR8, YCbCr8_CbYCr, YCbCr411_8_CbYYCrYY, YCbCr422_8_CbYCrY |
| `PayloadSize` | integer | RO | 15257088 | 0 to 4294967295, step 1 |
| `BinningSelector` | absent | | | |
| `BinningHorizontalMode` | absent | | | |
| `BinningHorizontal` | absent | | | |
| `BinningVerticalMode` | absent | | | |
| `BinningVertical` | absent | | | |
| `ExposureMode` | enumeration | RW | Timed | Timed |
| `ExposureTime` | float | RW | 40000 | 1 to 10000000 us, step 1 |
| `ExposureTimeAbs` | absent | | | |
| `ExposureAuto` | absent | | | |
| `GainSelector` | absent | | | |
| `Gain` | absent | | | |
| `GainRaw` | absent | | | |
| `GainAuto` | absent | | | |
| `BalanceRatioSelector` | absent | | | |
| `BalanceRatio` | absent | | | |
| `BalanceRatioAbs` | absent | | | |
| `BalanceWhiteAuto` | absent | | | |
| `AcquisitionMode` | enumeration | RW | Continuous | SingleFrame, MultiFrame, Continuous |
| `AcquisitionStart` | command | RW |  |  |
| `AcquisitionStop` | command | RW |  |  |
| `AcquisitionFrameRateEnable` | boolean | RW | false |  |
| `AcquisitionFrameRate` | float | RO | 6.170679569244385 | 0.10000000149011612 to 6.170679569244385 Hz, no step given |
| `AcquisitionFrameRateAbs` | absent | | | |
| `ResultingFrameRate` | absent | | | |
| `ResultingFrameRateAbs` | absent | | | |
| `DeviceLinkSpeed` | integer | RO | 125000000 | 0 to 9223372036854775807, step 1 |
| `DeviceLinkThroughputLimitMode` | enumeration | RW | Off | On, Off |
| `DeviceLinkThroughputLimit` | integer | RW | 125000000 | 1 to 125000000, step 1 |
| `TriggerSelector` | enumeration | RW | FrameStart | FrameStart |
| `TriggerMode` | enumeration | RW | Off | Off, On |
| `TriggerSource` | enumeration | RW | Software | Software |
| `TriggerActivation` | absent | | | |
| `TriggerSoftware` | command | RW |  |  |
| `ChunkModeActive` | boolean | RW | false |  |
| `ChunkSelector` | enumeration | RW | FrameID | OffsetX, OffsetY, Width, Height, Timestamp, ExposureTime, FrameID |
| `ChunkEnable` | boolean | RW | false |  |
| `GevTimestampTickFrequency` | absent | | | |
| `TimestampLatch` | absent | | | |
| `TimestampLatchValue` | absent | | | |
| `UserSetSelector` | enumeration | RW | Default | Default, UserSet0, UserSet1 |
| `UserSetLoad` | command | RW |  |  |
| `TestImageSelector` | absent | | | |
| `TestPattern` | enumeration | RW | ColorVerticalBar | Off, GreyVerticalRamp, GreyVerticalRampMoving, ColorVerticalBar, ColorHorizontalBar, ColorVerticalBarMoving |
| `ImageFilename` | absent | | | |
| `ImageFileMode` | absent | | | |

### `DEV_Cam1`: G1-030_VSWIR, mono

The rows that differ from `DEV_Cam2`'s; the rest are the same.

| Feature | Type | Access | Value | Range or choices |
|---|---|---|---|---|
| `DeviceModelName` | string | RO | Camera Simulator (G1-030_VSWIR) |  |
| `DeviceSerialNumber` | string | RO | 0D512 |  |
| `SensorWidth` | integer | RO | 656 | 0 to 4294967295, step 1 |
| `SensorHeight` | integer | RO | 520 | 0 to 4294967295, step 1 |
| `WidthMax` | integer | RO | 656 | 0 to 4294967295, step 1 |
| `HeightMax` | integer | RO | 520 | 0 to 4294967295, step 1 |
| `Width` | integer | RW | 656 | 1 to 656, step 1 |
| `Height` | integer | RW | 520 | 1 to 520, step 1 |
| `OffsetX` | integer | RW | 0 | 0 to 0, step 1 |
| `OffsetY` | integer | RW | 0 | 0 to 0, step 1 |
| `PixelFormat` | enumeration | RW | Mono8 | Mono8, Mono10, Mono12, Mono10p, Mono12p |
| `PayloadSize` | integer | RO | 341120 | 0 to 4294967295, step 1 |
| `AcquisitionFrameRate` | float | RO | 23.403331756591797 | 0.10000000149011612 to 23.403331756591797 Hz, no step given |

### `DEV_Cam3`: no preset, colour

The rows that differ from `DEV_Cam2`'s; the rest are the same.

| Feature | Type | Access | Value | Range or choices |
|---|---|---|---|---|
| `DeviceModelName` | string | RO | Camera Simulator |  |
| `DeviceSerialNumber` | string | RO | 0D4A9 |  |
| `SensorWidth` | integer | RO | 1024 | 0 to 4294967295, step 1 |
| `SensorHeight` | integer | RO | 768 | 0 to 4294967295, step 1 |
| `WidthMax` | integer | RO | 1024 | 0 to 4294967295, step 1 |
| `HeightMax` | integer | RO | 768 | 0 to 4294967295, step 1 |
| `Width` | integer | RW | 1024 | 8 to 1024, step 8 |
| `Height` | integer | RW | 768 | 2 to 768, step 2 |
| `PayloadSize` | integer | RO | 2359296 | 0 to 4294967295, step 1 |
| `AcquisitionFrameRate` | float | RO | 16.985321044921875 | 0.10000000149011612 to 16.985321044921875 Hz, no step given |

### Every feature

68 features, by type:

- **boolean** (3): `AcquisitionFrameRateEnable`, `ChunkEnable`, `ChunkModeActive`
- **command** (6): `AcquisitionStart`, `AcquisitionStop`, `TestEventGenerate`, `TriggerSoftware`, `UserSetLoad`, `UserSetSave`
- **enumeration** (18): `AcquisitionMode`, `ChunkSelector`, `DeviceLinkThroughputLimitMode`, `DeviceRegistersEndianness`, `DeviceTLType`, `DeviceType`, `EventNotification`, `EventSelector`, `ExposureMode`, `PixelFormat`, `PixelSize`, `TestPattern`, `TestPatternGeneratorSelector`, `TriggerMode`, `TriggerSelector`, `TriggerSource`, `UserSetDefault`, `UserSetSelector`
- **float** (2): `AcquisitionFrameRate`, `ExposureTime`
- **integer** (19): `DeviceLinkSpeed`, `DeviceLinkThroughputLimit`, `DeviceSFNCVersionMajor`, `DeviceSFNCVersionMinor`, `DeviceSFNCVersionSubMinor`, `DeviceTLVersionMajor`, `DeviceTLVersionMinor`, `DeviceTLVersionSubMinor`, `Height`, `HeightMax`, `OffsetX`, `OffsetY`, `PayloadSize`, `SensorHeight`, `SensorWidth`, `TLParamsLocked`, `Timestamp`, `Width`, `WidthMax`
- **other** (15): `AcquisitionFrameCount`, `ChunkExposureTime`, `ChunkFrameID`, `ChunkHeight`, `ChunkOffsetX`, `ChunkOffsetY`, `ChunkTimestamp`, `ChunkWidth`, `EventAcquisitionEnd`, `EventAcquisitionEndFrameID`, `EventAcquisitionEndTimestamp`, `EventAcquisitionStart`, `EventAcquisitionStartTimestamp`, `EventTest`, `EventTestTimestamp`
- **string** (5): `DeviceFamilyName`, `DeviceModelName`, `DeviceSerialNumber`, `DeviceVendorName`, `DeviceVersion`

The 15 under **other** read only when they apply: the chunks' values with chunks on, the events' with an event, `AcquisitionFrameCount` in `MultiFrame` acquisition.

## Grabbing

30 s each, at the largest size, continuous acquisition, 8 frames announced, the default 40 ms exposure. The rate is from the first frame to the last; gaps are frame IDs skipped; padding is `PayloadSize` against width × height × bytes a pixel.

| Camera | Format | Size | Frames | Rate (fps) | Data (MB/s) | Interval median / p99 / most (ms) | Gaps | Incomplete | Padding | Other builds |
|---|---|---|---|---|---|---|---|---|---|---|
| `DEV_Cam2` | Mono8 | 2464 × 2064 | 371 | 12.39 | 63.0 | 80.7 / 81.0 / 82.5 | 0 | 0 | none | none |
| `DEV_Cam2` | Mono12 | 2464 × 2064 | 247 | 8.24 | 83.8 | 121.4 / 121.9 / 122.0 | 0 | 0 | none | none |
| `DEV_Cam2` | Mono12p | 2464 × 2064 | 296 | 9.90 | 75.5 | 101.0 / 102.1 / 103.3 | 0 | 0 | none | another session's `cargo` and `rustc` by its end |
| `DEV_Cam2` | BayerRG8 | 2464 × 2064 | 371 | 12.39 | 63.0 | 80.7 / 81.2 / 81.7 | 0 | 0 | none | none |
| `DEV_Cam2` | RGB8 | 2464 × 2064 | 185 | 6.17 | 94.2 | 162.0 / 164.1 / 165.3 | 0 | 0 | none | another session's `cargo` by its end |
| `DEV_Cam1` | Mono8 | 656 × 520 | 702 | 23.40 | 8.0 | 42.7 / 42.9 / 43.1 | 0 | 0 | none | another session's `cargo` and `link` at its start |
| `DEV_Cam1` | Mono12 | 656 × 520 | 659 | 22.00 | 15.0 | 45.5 / 45.7 / 45.8 | 0 | 0 | none | none |
| `DEV_Cam3` | BayerRG8 | 1024 × 768 | 648 | 21.60 | 17.0 | 46.3 / 46.5 / 46.7 | 0 | 0 | none | none |
| `DEV_Cam3` | RGB8 | 1024 × 768 | 509 | 16.99 | 40.1 | 58.9 / 59.2 / 59.4 | 0 | 0 | none | none |

Run at 23:08 to 23:13. Other builds are by `tasklist`'s count of `rustc`, `cargo` and `link` before and after each run; they didn't change these rates, which the simulator computes.

- **A frame takes its exposure, then its transfer at the link's speed,** one after the other: the interval is the exposure plus `PayloadSize` over `DeviceLinkSpeed`, 125,000,000 bytes a second, to within 0.1 ms in every row. Mono8 at 2464 × 2064 is 40 + 40.7 ms. `AcquisitionFrameRate`'s most, read-only while `AcquisitionFrameRateEnable` is false, is the same figure. A camera that exposes the next frame while it sends the last is faster: the G1-510c's preset gives a throughput limit of 117,988,147 bytes a second, 23.2 frames of Mono8, where the simulator gives 12.4 at the default exposure.
- **Mono12 comes in 16 bits a pixel, Mono12p packed in 12,** and the packed format is the faster, as it has less to carry.
- **No row padding:** each frame's bytes were its width × height × bits a pixel, as `PayloadSize` said. VmbC's frame has no padding field.
- **Frame IDs count every frame,** with no gap and none out of order. **Timestamps are the camera's ticks, in nanoseconds** here: the ticks between frames match the intervals, 80,685,500 for 80.7 ms. No feature says their rate.
- **The first frame came 47 to 180 ms** after the grab started: about one frame's time.

## Checks

`genicam-probe vimba checks`, on `DEV_Cam2` in RGB8, its default, and `DEV_Cam1` in Mono8, at 23:15. Other builds weren't counted; the rates below are the simulator's arithmetic, as above. Each check puts back what it changed.

- **No automatic anything:** `ExposureAuto`, `GainAuto` and `BalanceWhiteAuto` are absent. So are `Gain` and the binning features.
- **The software trigger works,** but slowly. With `TriggerMode` `On` and `TriggerSource` `Software`, no frame came in the second before a trigger, and each of 5 triggers gave one frame, about two frames' time after it: 305 to 324 ms on `DEV_Cam2`, 74 to 94 ms on `DEV_Cam1`.
- **The exposure takes its time:** on `DEV_Cam1`, 249, 78.6, 19.0, 9.7 and 4.9 fps at 1, 10, 50, 100 and 200 ms; on `DEV_Cam2`, 7.7 to 3.1 fps. Each is the model above, but for 1 ms, where both ran a little slower than it.
- **`AcquisitionFrameRate` holds the rate** once `AcquisitionFrameRateEnable` is true, when it becomes writable: asked for half, 3.087 and 11.702 fps, both cameras gave it.
- **`DeviceLinkThroughputLimit` holds the link:** with its mode `On` and 25,000,000 bytes a second, `DEV_Cam2` fell from 6.17 to 1.54 fps, and `DEV_Cam1` from 23.40 to 18.64: the transfer at the limit, then the exposure.
- **While grabbing,** `ExposureTime` takes a change; `PixelFormat` and `Width` are refused, with `InvalidAccess`.
- **ROI:** on `DEV_Cam2`, `Width` and `OffsetX` come in steps of 8, `Height` and `OffsetY` in steps of 2, the least ROI 8 × 2; on `DEV_Cam1`, every step is 1. An offset's most is what the size leaves: 0 at full size. A quarter ROI raised `DEV_Cam2`'s rate from 6.18 to 14.18 fps, as it has a quarter of the transfer.

## Bayer formats' colours

Vimba X's Windows release notes list, among the Viewer's known issues, wrong colours from colour interpolation when the Camera Simulator's test image moves in a Bayer format. **The simulator's Bayer data has the right colours:** the probe reads a Bayer frame as its 2 × 2 tiles, without interpolating, and `DEV_Cam2`'s BayerRG8 frames gave the same mean colour in each eighth across as its RGB8 and BGR8 frames, to the unit, with `TestPattern` `ColorVerticalBar` and with `ColorVerticalBarMoving`. Saved and looked at, the moving pattern's BayerRG8 frame shows the same bars as its RGB8 frame, yellow, magenta, red, white, cyan, green, blue and black, repeated across it; so the eighths' means are mixtures.

| Format | `TestPattern` | Mean colour of each eighth, left to right |
|---|---|---|
| BayerRG8 | `ColorVerticalBar` | 165 165 130 · 165 96 130 · 102 110 110 · 89 150 124 · 139 139 157 · 165 122 130 · 129 89 89 · 89 160 130 |
| RGB8 | `ColorVerticalBar` | the same |
| BGR8 | `ColorVerticalBar` | the same |
| BayerRG8 | `ColorVerticalBarMoving` | 163 163 132 · 165 97 130 · 104 109 109 · 89 152 124 · 137 137 158 · 165 124 130 · 130 89 89 · 89 158 130 |
| RGB8 | `ColorVerticalBarMoving` | the same |

So the wrong colours are the Viewer's interpolation's. A debayer of our own, such as the HAL's, should be checked against RGB8 on the moving pattern, where interpolating across the bars' edges is hardest.

## Our images

**A camera of the simulator shows our image when its configuration names it** in `CustomImagesPath`: a 24-bit colour or 8-bit grey BMP, a folder of them, or a text file listing them. The first image's size becomes `WidthMax` and `HeightMax`, and `TestPattern` reads `Off`. Since the configuration lives beside the transport layer, in `Program Files`, the probe copies the transport layer and its presets to a folder of its own, writes a configuration there with two cameras of ours, and starts VmbC with that copy. Vimba X's own files are left as they are.

The cameras: `DEV_Ours`, preset G1-510c, and `DEV_OursMono`, preset G1-040m, both given a 640 × 480 BMP of eight grey bars, black to white, with a red, a green and a blue square on them.

| Camera | Frame | Size | Mean colour of each eighth, left to right |
|---|---|---|---|
| | Ours | 640 × 480 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| `DEV_Ours` | Mono8 | 640 × 480 | 0 0 0 · 38 38 38 · 71 71 71 · 111 111 111 · 144 144 144 · 168 168 168 · 201 201 201 · 254 254 254 |
| `DEV_Ours` | BayerRG8 | 320 × 240 | 0 0 0 · 52 33 33 · 86 66 66 · 100 120 99 · 133 154 132 · 167 167 188 · 200 200 221 · 255 255 255 |
| `DEV_Ours` | RGB8 | 640 × 480 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| `DEV_Ours` | BGR8 | 640 × 480 | the same as RGB8 |
| `DEV_OursMono` | Mono8 | 640 × 480 | the same as `DEV_Ours`' Mono8 |

Every format carries our image the right way up and round: RGB8 and BGR8 exactly, BayerRG8 within 1, read as its tiles at half size, and Mono8 as its brightness. So the simulated specimen can be shown through the simulator, by a configuration a driver's tests write.

## Sharing (plan §7.4)

`genicam-probe vimba share`, on `DEV_Cam1`, with `SynchronizeOpenState` `True` in the simulator's configuration, as installed:

- **In one process, a second open is refused** with `InUse`, and the first's grab goes on. So two tests in one process can't open the same simulated camera at once: each needs a camera of its own, or to take turns.
- **Another process opened it,** and grabbed 23 frames a second while this one grabbed from it, and the first's grab went on. It opened it too after this one closed it, and after a process holding it was killed; and this one opened it while another held it.
- So **`SynchronizeOpenState` didn't keep two processes apart,** though the configuration's own comment says that with it, only one of a user's processes can access a camera; these were all one user's. Tests mustn't count on it to.
- **Two cameras at once,** `DEV_Cam1` and `DEV_Cam2`, opened in one process.

## The Alvium 1800 U-507m

From 2026-12-27 an Allied Vision Alvium 1800 U-507m is attached to the laptop over USB, in the MIChrome 20's place by the owner's word. What follows is its own, measured through VmbC 1.3.2 and the AVT USB Transport Layer 1.7.1.0 by `tetera-vimba`'s tests on a camera, with `TETERA_VIMBA_CAMERA=DEV_1AB22C00CBC8`, and its examples `features` and `measure` (P2.26). The camera moves nothing, and was left as its default user set has it.

### The camera

| | |
|---|---|
| Windows' device | `USB\VID_1AB2&PID_0001\01494` |
| VmbC's ID | `DEV_1AB22C00CBC8` |
| Model, serial number | `1800 U-507m`, of the `ALVIUM` family; 01494 |
| Firmware | `DeviceFirmwareVersion` 14.3.4646D35D; `DeviceVersion` 14634 |
| Sensor | 2464 × 2056, mono, a global shutter (`SensorShutterMode`), 12 bits (`SensorBitDepth` `Bpp12`, or `Adaptive`) |
| Link | `DeviceLinkSpeed` 450,000,000 bytes a second; `DeviceLinkThroughputLimitMode` `On`, at 200,000,000 |
| Features | 299, where each simulated camera has 68: `cargo run -p tetera-vimba --example features -- DEV_1AB22C00CBC8` lists them, with their values and ranges |
| Temperature | `DeviceTemperature` of the mainboard, 44.5 to 46.5 °C |

**VmbC lists it first,** started from `VmbC.xml`, before the simulator's `DEV_Cam1` to `DEV_Cam3`. So the provider `vimba` with its `serial` empty opens the Alvium. A configuration meant for the simulator has to name its camera, or start Vimba X with the simulator's transport layer alone, as P2.05's tests do both; `configs/allied-vision-simulated.toml` does neither (P2.26's notes).

### Beside the simulator

The walk-through's names, as the Alvium has them, beside `DEV_Cam1`, the simulator's mono camera:

| Where in the walk-through | Name | `DEV_Cam1` | The Alvium 1800 U-507m |
|---|---|---|---|
| `model`, `serial` | `DeviceModelName`, `DeviceSerialNumber` | `Camera Simulator (G1-030_VSWIR)`, `0D512` | `1800 U-507m`, `01494` |
| `modes` | `WidthMax` × `HeightMax` | 656 × 520 | 2464 × 2056 |
| `formats` | `PixelFormat`'s choices | Mono8, Mono10, Mono12, Mono10p, Mono12p | The same five; Mono8 by default |
| `max_fps` | `AcquisitionFrameRate`'s most | 23.40 at 40 ms: the exposure, then the transfer | 34.937 in Mono8, read-only while `AcquisitionFrameRateEnable` is false: each format's below |
| `pixel_um` | `SensorPixelWidth` | Absent | Absent, though the data sheet gives 3.45 µm |
| `binnings` | `BinningHorizontal`, `BinningVertical` | Absent | 1 to 8 each way, `BinningSelector` `Digital` alone |
| Binning's modes | `BinningHorizontalMode`, `BinningVerticalMode` | Absent | `Sum`, the default, and `Average` |
| `roi` | `Width`, `Height`, `OffsetX`, `OffsetY` | Steps of 1 | `Width` from 8 in steps of 8, `Height` from 8 in steps of 2, the offsets in steps of 4 |
| `exposure_ms` | `ExposureTime` in µs | 1 to 10,000,000, in steps of 1 | In Mono8, 27.232 to 10,000,000.727, in steps of 13.495, 4,993.374 by default; each format's below |
| `exposure_auto` | `ExposureAuto` | Absent | `Off`, `Once`, `Continuous` |
| `gain` | `Gain` in dB | Absent | 0 to 48, a step of 0.1 given; `GainSelector` `All` alone; `GainAuto` `Off`, `Once`, `Continuous` |
| `white_balance` | `BalanceRatioSelector`, `BalanceRatio` | Absent | Not among its features, and `NotImplemented`, as the next row says |
| `white_balance.auto` | `BalanceWhiteAuto` | Absent | Not among its features, and VmbC says `NotImplemented` (-17) of it, as of `BalanceRatioSelector` and `BalanceRatio`: features its description has and this mono model doesn't implement. Of a name its description hasn't, such as `SensorPixelWidth`, VmbC says `NotFound` (-3) |
| `frame_rate` | `AcquisitionFrameRateEnable`, `AcquisitionFrameRate` | Off by default; from 0.1 to the most once on | Off by default; from 0.0000104 to the most once on |
| `triggers` | `TriggerSelector`, `TriggerSource`, `TriggerSoftware` | `FrameStart` alone; `Software` alone | Seven selectors, `FrameStart` among them; `Software`, `Line0` to `Line3`, the timers, the counters and two software signals; a `TriggerDelay` |
| `wait` | The automatic settings reading `Off` | Nothing to wait for | `ExposureAuto` reads `Off` again once a run `Once` has settled |
| Timestamps | VmbC's frame's | Nanoseconds | Nanoseconds; `TimestampLatch` latches the camera's clock into `TimestampLatchValue` |
| Dropped frames | VmbC's frame ID | Never a gap | A gap for each frame VmbC had no buffer for: [Frames lost](#frames-lost) |
| A firmware version | `DeviceFirmwareVersion` | Absent | A vendor feature, read-only |
| User sets | `UserSetSelector`, `UserSetLoad` | `Default`, `UserSet0`, `UserSet1` | `Default`, `UserSet1` to `UserSet4`; `UserSetDefault` `Default`; `UserSetSave` unavailable, with `Default` selected |
| Test patterns | `TestPattern` | `Off`, `GreyVerticalRamp`, `GreyVerticalRampMoving`, `ColorVerticalBar`, `ColorHorizontalBar`, `ColorVerticalBarMoving` | `Off`, `ColorHorizontalBar`, `ColorVerticalBar`, `GreyAlternatingStripe`, `GreyAlternatingPixel`, `GreyVerticalBar1`, `GreyVerticalBar2`, `GreyHorizontalRamp`, made by the sensor (`TestPatternGeneratorSelector` `Sensor`) |

Its other features include `Gamma` (0.4 to 2.4, 1 by default), `BlackLevel`, `ContrastEnable`, the intensity controller its automatic exposure aims with, four counters, two timers, a sequencer, file access, and the chunks `ExposureTime`, `Gain`, `Timestamp`, the size and the offsets, `LineStatusAll` and `SequencerSetActive`.

### What the core makes of it

`tests/camera.rs` runs the HAL's camera suite on it and prints its capabilities, and `tests/camera_features.rs` checks them against the camera's own features:

| HAL format | The camera's | Exposure (ms) | Its step (ms) | Most (fps) |
|---|---|---|---|---|
| Mono8 | Mono8 | 0.027232 to 10,000.000727 | 0.013495 | 34.937 |
| Mono16, 10 bits | Mono10p | 0.029172 to 10,000.002020 | 0.015434 | 30.576 |
| Mono16, 12 bits | Mono12p | 0.032242 to 10,000.013495 | 0.018505 | 25.538 |

- **Each format has its own exposures,** as P0.14 asked. Mono10 and Mono12, in 16 bits, are slower again: from 0.038384 ms, in steps of 0.024646, at 19.211 fps. So the packed formats the core chooses are the faster, as on the simulator.
- **The step is a line's time,** and the least exposure a line's and 13.737 µs, in every format. In Mono10p, Mono12p and the 16-bit formats a line is what the link's limit takes for its bytes: 3,080, 3,696 and 4,928 bytes at 200,000,000 a second are 15.40, 18.48 and 24.64 µs. Mono8's 2,464 bytes would take 12.32 µs, and its line is the sensor's 13.495 µs. A frame at the least exposure takes 2,112 to 2,121 lines: its 2,056 rows and some 60 more. These are worked from the figures above.
- **Binned 2 × 2,** Mono8 takes the same exposures as unbinned: the HAL's one range for a mode and a format holds.
- **Binning** is 1, 2 or 4 each way, but not 1 × 1. The core offers the factors up to 4 by which the whole sensor, binned, is a size the camera takes: by 3, its 2464 × 2056 would be 821 × 685, and its widths go in steps of 8 and its heights in steps of 2. Its modes are `Sum` and `Average`.
- **The gain** is a factor of 1 to 251.19, 0 to 48 dB, without a step: the camera takes any value in dB, to a float's precision, though it gives a step of 0.1. A factor of 4, 12.0412 dB, reads back 12.0412.
- **No pixel size and no white balance;** the `FreeRun` and `Software` triggers; stamps from the camera's ticks.
- **The default configuration** is Mono8, unbinned, at 10.000037 ms, the step nearest 10 ms, with a gain of 1.
- **The link's limit can change what the core read** when it opened the camera.
  - `DeviceLinkThroughputLimit` at 100,000,000, where it is 200,000,000 by default, slows every format. Mono8's exposures start at 0.038384 ms, in steps of 0.024646, at 19.211 fps, and the capabilities still say 0.027232, 0.013495 and 34.937.
  - With `DeviceLinkThroughputLimitMode` `Off`, every format takes Mono8's figures, the sensor's line.
  - The camera takes neither while it streams. Of the other vendor features tried, none changed a figure: `SensorBitDepth` `Adaptive`, several regions, the sharpening and noise filters, the defect pixels' correction off, lens shading, the LUT, contrast and the chunks.
  - Left for the core, in P2.26's notes, with the figures for each format.

### Binning, on its test pattern

`GreyHorizontalRamp`, the sensor's own, rises across the frame and is the same down it: in Mono12 by about 4 a pixel, over the 12 bits in 1024 pixels, then from 0 again. On it, in Mono12, every pixel of each binning the core offers, in each mode, is what the unbinned frame bins to: the sum of its sites, at most 4095, or their mean, rounded half up. **The camera bins at 12 bits,** and each shallower format carries the deepest's top bits, binned or not: Mono8 is Mono12 less its 4 lowest bits. So a sum binned in Mono8 is the 12-bit sum's top bits, not the sum of Mono8's pixels.

### Automatic exposure

- **It aims at `IntensityControllerTarget`,** 50 % of the scale by default, within `IntensityControllerTolerance`, 5 %: a mean of 127.5 ± 12.75 in 8 bits, over the whole frame (`IntensityControllerRegion` `FullImage`). `ExposureAutoMin` is the least exposure and `ExposureAutoMax` 9 s by default; `IntensityAutoPrecedence` is `MinimizeNoise`.
- **Once,** in two runs: from 1 ms, it settled at 88.6 ms after 309 ms and 5 frames; from the default 10 ms, at 169.1 ms after 717 ms and 7 frames. Its frames' mean was 125.2 both times. `ExposureAuto` reads `Off` once it has settled, and the core, reading it back every 100 ms, says so; the HAL suite's `automatic_settings_settle_once` passed.
- **Continuously,** from an eighth of what `Once` chose, 21.1 ms: its frames were as bright as it aims after 6 frames, at 158.8 ms. The core's configuration and the frames' labels follow the camera's exposure, read back every 100 ms; turned off, the exposure stays where it was.
- **`GainAuto` is the core's,** and off: the HAL has no automatic gain.

### Changes while streaming

From a quarter of 169.1 ms to 169.1 ms, and from a gain of 1 to 4 at the quarter, each while streaming:

- **A new exposure reached the frames one frame late:** the first frame after the change came at the old exposure. The core labels it with the new one, as it labels each frame from the configuration it last wrote. Left for the core and the HAL, in P2.26's notes.
- **A new gain reached the next frame.**
- **Neither restarted the stream:** the frames came one after another, none lost.

A probe since deleted streamed at 40 ms on the raw device to see where each change lands. It had the camera's chunks on, counter 0 counting the exposures begun, and the camera's clock latched around each write (P2.26's notes, with the frames):

- **A frame's stamp is when its exposure began:** a frame at a new 160 ms is stamped 8.8 ms after the write that set it.
- **A new exposure reaches the next exposure the camera begins.** The frame being exposed as the write lands keeps the old one: one frame each time, at 40 ms and at 160 ms, by the counter.
- **A new gain reaches every frame read out after it lands,** the one still being exposed among them. So a gain's change reaches the frames a frame sooner than an exposure's, unless the write falls between two exposures.
- **Its chunks:**
  - `ChunkExposureTime` was each frame's exposure, every time.
  - `ChunkGain` is the gain as the exposure began, so a frame read out at a new gain can carry the old one.
  - `ChunkEnable` takes a write only while `ChunkModeActive` is off, and `ChunkModeActive` only while stopped.
  - The exposure's and the gain's chunks add 32 bytes to a frame's `PayloadSize` of 5,065,984, and change none of the figures above.
- **A frame's period changes a frame late.** After 160 ms became 40 ms, the next frame began 280.4 ms after the last: the old 160.4 ms period, plus the 120 ms the exposure lost, as if the camera kept that frame's end where the old period put it. Then frames began every 40.4 ms.
- **What it takes while streaming:**
  - It takes `ExposureTime`, `Gain`, `Gamma` and `DevicePowerSavingMode`.
  - It doesn't take `PixelFormat`, `Width`, the binning, `SensorBitDepth`, the link's limit or its mode, `TestPattern`, `BlackLevel`, `ConvolutionMode` or `ChunkModeActive`. VmbC reads them as not writable then, and a write fails with `InvalidAccess`.

### Commands

- **`UserSetLoad`,** of the default set, returns in 152.6 to 155.0 ms, once the set has loaded: every feature read next is the set's, and `VmbFeatureCommandIsDone`, asked by a probe since deleted, says it is done at its first asking. So the driver's `execute`, which doesn't ask, needs no wait on this camera.
- **`TimestampLatch`** latches the camera's clock into `TimestampLatchValue`, in nanoseconds.
- **What it keeps through a power cycle,** by its features' descriptions:
  - the values `UserSetDefault`, `CorrectionSetDefault` and `DeviceUserID`;
  - what `UserSetSave`, `LUTSaveAll` and `LensShadingSaveAll` write to its non-volatile memory;
  - what `FileOperationExecute` writes to, or deletes from, its files, its firmware among them.

  P2.26's notes list each.
- **`TriggerSoftware` just after the stream starts gives its frame:** the HAL suite's `a_software_trigger_gives_one_frame_each` passed with no wait, where pylon's emulator loses such a trigger (P2.04). `AcquisitionStatusSelector` hasn't `FrameTriggerWait`, though the camera's events and its lines' sources have it.

### Its frames' timing

`measure`, built for release as the server ships, ran on a quiet machine at 17:28 on 2026-12-27, 15 s for each stream, as P0.14 asked:

| Stream | Frames | Rate (fps) | The camera's most (fps) | Interval: median, p99, most (ms) | Lost | Arrival less `exposure_start` (ms) | Jitter: σ, p99, most (ms) | Drift (ppm) |
|---|---|---|---|---|---|---|---|---|
| Mono8 at its least exposure | 526 | 34.940 | 34.937 | 28.662, 31.314, 32.522 | 0 | 28.818 | 0.807, 2.437, 3.415 | −37.00 |
| Mono16 of 10 bits, as Mono10p, at its least | 460 | 30.589 | 30.576 | 32.705, 45.719, 48.365 | 0 | 42.785 | 3.834, 14.164, 21.136 | 26.17 |
| Mono16 of 12 bits, as Mono12p, at its least | 385 | 25.538 | 25.538 | 39.193, 53.490, 76.608 | 0 | 49.482 | 4.311, 14.436, 35.878 | −46.07 |
| The default configuration, Mono8 at 10.000037 ms | 526 | 34.939 | 34.937 | 28.683, 30.960, 32.833 | 0 | 39.452 | 0.828, 2.351, 4.789 | −46.71 |

- **Every format ran at the camera's rate,** none lost; the intervals' median is its frame's time.
- **Arrival less `exposure_start` isn't a latency the camera gives.**
  - The core anchors `exposure_start` at a stream's first frame: when it took the frame from VmbC, less its exposure and the fastest frame's time, 28.6, 32.7 and 39.2 ms in the three formats. From there it keeps the camera's spacing.
  - The example takes each frame's arrival in its sink, which the core calls once it has unpacked the frame. So the column holds the exposure and the fastest frame's time; the core's work on a frame before the sink; and how much later than the first frame the rest came, the drift included.
  - Beyond the exposure and the fastest frame's time, the column is 0.2 ms in Mono8 at its least exposure and 0.8 ms at 10 ms, where the core's work is a copy. In each 16-bit format it's about 10 ms: most likely the core's unpacking of the packed format, which took about 180 ms a frame in a dev build.
- **The jitter** is the arrival's spread about a line fitted through the run: σ of 0.8 ms in Mono8, and 3.8 to 4.3 ms in the 16-bit formats, whose frames the core unpacks before the sink.
- **The drift.** The camera's stamps, as the core maps them, gain about 40 µs a second on the laptop's clock: −37.0 and −46.7 ppm in Mono8's two runs, each about ±8 ppm from its jitter. The 16-bit runs' +26 and −46 are within their ±41 and ±51. The core maps the ticks once, at a stream's first frame, keeping the camera's spacing, as `Stamps::Camera` says. So a stream's `exposure_start` drifts from the laptop's clock by about 2.4 ms a minute, 144 ms an hour.
- **On a software trigger,** at the default configuration, 100 frames:
  - each came 39.4 to 44.0 ms after `trigger` was called, median 40.3: its exposure and a readout;
  - the core put each exposure's start 0.48 to 1.24 ms after the call, median 0.70, as anchored at the run's first frame. The spread, 0.76 ms, is the command's way to the camera and the laptop's timing, with about 0.16 ms of drift over the run's 4 s.
- **A dev build kept up in Mono8 alone,** while `tetera-genicam` wasn't optimised in dev builds. A first run, a dev build, ran Mono10p and Mono12p at 5.1 fps, losing 361 and 288 of the camera's frames in 15 s: the core's unpacking held VmbC's thread for about 180 ms a frame (P2.26's notes). Its Mono8 ran as release's, at 34.940 and 34.936 fps. On the trigger, its anchor put the exposure's start 0.87 to 1.45 ms after the call, where release's put it 0.48 to 1.24. P0.01 has optimised `tetera-genicam` in dev builds since, in `fa0d167`; no dev build has run on the camera since.

### Frames lost

- **A sink that holds VmbC's thread loses the camera's frames.** The core calls a sink on the SDK's thread, and VmbC's buffer goes back once the call returns. In two runs, a sink held for 16 and for 20 exposures, past the 8 buffers the core queues, lost 8 and 12 frames as gaps in the frame IDs, `Missed`, and one more each that came incomplete, `Broken`. The core counted every one, and the stream went on.
- **The camera's counter agrees:** counter 0, counting `ExposureActive` from the stream's start, counted one exposure more than the stream numbered, the frames delivered and lost together, in both runs: 34 to 33, and 44 to 43.
- **The counters keep their counts** from one stream to the next, and through a close, until `CounterValue` is set.

### Sharing

**Another process is refused the camera this one holds:** it lists it, but `VmbCameraOpen` gives `InUse` (-27), which the driver and the core say as `Busy`, and the first process's stream goes on, frame after frame. The simulator let another process open its camera (above).

### What differs from the simulator

- **Its description has features the model doesn't implement,** the white balance's, and VmbC says `NotImplemented` of them, where it says `NotFound` of a name the description hasn't, as the simulator does of each name the core asks for and it lacks. The driver takes both as absent (P2.26): without that, the core couldn't open the camera, as it reads `BalanceWhiteAuto`.
- **299 features to 68:** gain, automatic exposure and gain, binning, a firmware version, line triggers, counters, timers and a sequencer. No pixel size, as on the simulator.
- **The link's limit is on,** at 200,000,000 bytes a second of its 450,000,000, where the simulator's is off. It sets the rate and the exposures' step of every format but Mono8.
- **Frames are lost and broken** when VmbC has no buffer for them; the simulator's never are.
- **Another process can't open it** while this one holds it.
- **Its test patterns are the sensor's:** binning and each format's depth act on them, so a test can check the pixels.

## What the simulator can't show (for P2.05)

- **A camera's timing.** Exposure and transfer follow one another, where a camera that overlaps them is faster; a software trigger's frame comes two frames' time later; the first frame comes after about one. Its manual says its timing isn't a real camera's.
- **A link under load.** It models the link's speed and `DeviceLinkThroughputLimit` exactly, as arithmetic: it never runs short of bandwidth or drops a packet, and a busy host doesn't change it.
- **Frames dropped or incomplete.** Its frame IDs never skipped, and no frame came incomplete; it has nothing to make one fail.
- **A camera that goes.** It has no way to unplug a camera.
- **Gain, automatic exposure, white balance and binning:** it has none of them. Nor a pixel size, nor a firmware version.
- **A real model's features.** Each simulated camera has the same 68, whatever model its preset names; its manual says they aren't the real model's.
- **A timestamp's rate.** Its ticks are nanoseconds, but nothing says so.
- **Chunks,** not tried: `ChunkModeActive`, `ChunkSelector` and `ChunkEnable` are there, with chunks for the size, offsets, exposure, timestamp and frame ID.

## The walk-through's † names, on the simulator

[The HAL's walk-through](../hal-walkthrough/camera.md) marks with † each name not yet seen on an SDK; every Vimba X name is one. As the simulated cameras have them:

| Where in the walk-through | Name | On the simulator |
|---|---|---|
| `model`, `serial` | `DeviceModelName`†, `DeviceSerialNumber`† | Present: `Camera Simulator (G1-510c)`, `02775`, as VmbC's camera info also gives them |
| `modes` | `WidthMax` × `HeightMax`, as pylon | Present, read-only: the preset's size, or our image's |
| `formats` | `PixelFormat`'s choices† | Colour: Mono8, Mono10, Mono12, Mono10p, Mono12p, BayerRG8, BayerRG10, BayerRG10p, BayerRG12, BayerRG12p, RGB8, BGR8, YCbCr8_CbYCr, YCbCr411_8_CbYYCrYY, YCbCr422_8_CbYCrY. Mono: the first five. RGB8 is a colour camera's default |
| `max_fps` | `AcquisitionFrameRate`'s most† | Present, read-only unless enabled: one frame's exposure and transfer, at the exposure and format set |
| `pixel_um` | `SensorPixelWidth`, as pylon | Absent |
| `binnings` | `BinningHorizontal`†, `BinningVertical`† | Absent |
| `roi` | `OffsetX`, `OffsetY`, `Width`, `Height` with increments, as pylon† | Present: steps of 8 and 2 on a colour camera, 1 on a mono one; an offset's most is what the size leaves |
| `exposure_ms` | `ExposureTime`† in µs | Present: 1 to 10,000,000 µs, in steps of 1, 40,000 by default |
| `exposure_auto` | `ExposureAuto`† | Absent |
| `gain` | `Gain`† in dB | Absent, as are `GainRaw` and `GainAuto` |
| `white_balance` | `BalanceRatioSelector`, `BalanceRatio`, as pylon† | Absent |
| `white_balance.auto` | `BalanceWhiteAuto`† | Absent |
| `frame_rate` | `AcquisitionFrameRateEnable`, `AcquisitionFrameRate`, the same† | Present: off by default; once on, the rate is writable and held |
| `triggers` | `TriggerMode`, `TriggerSource` `Software`, `TriggerSoftware`, the same† | Present: `FrameStart` the only selector, `Software` the only source; one frame for each trigger |
| `roi`, setting it | `Width`, `Height`, `OffsetX`, `OffsetY`† in an order that keeps each in range | The offsets' ranges shrink as the size grows: an offset's most is what the size leaves. Refused while grabbing |
| `stop` | `AcquisitionStop`† | Present. The probe runs it, then `VmbCaptureEnd`, which waits for the frame callback in progress, then flushes the queue and revokes the frames |
| `snap` | a software trigger† | Works, two frames' time after the trigger |
| `trigger` | `TriggerSoftware`† | As above |
| `wait` | the same† as pylon: the automatic settings to read `Off` | Nothing to wait for: no automatic settings |
| Timestamps | `ChunkTimestamp`† | Present among the chunks, not tried. VmbC's frame carries a timestamp of its own, in nanoseconds here |
| Dropped frames | `FrameID`† | VmbC's frame carries a frame ID, which counts every frame; `ChunkFrameID` too, not tried |

## What the HAL's draft lacks, from Vimba X (for P0.14)

- **A camera without gain.** `CameraCapabilities::gain` is a `Stepped`, not an `Option`; the simulated cameras have no `Gain`. A driver could give a range of one value, unless the HAL says how a camera without gain shows.
- **Packed formats.** Mono10p, Mono12p, BayerRG10p and BayerRG12p carry 10 or 12 bits a pixel without padding; core's `PixelFormat` has 16-bit words only. A driver can choose the unpacked formats, at the cost of the link: Mono12 ran at 8.24 fps where Mono12p ran at 9.90.
- **BGR8 and the YCbCr formats,** which a driver can leave out while RGB8 is offered.
- **`max_fps` for each format** means setting each format and the shortest exposure, then reading `AcquisitionFrameRate`'s most: there is no `ResultingFrameRate`.
- **A tick rate for timestamps:** nanoseconds here, with no feature saying so.

Microscope's Vimba X code only loaded VmbC and counted cameras; the spike's `vimba.rs` is the start for P2.05: features by type, grabbing with re-queued frames, the simulator's check, and a copy of the simulator with cameras of the tests' own.
