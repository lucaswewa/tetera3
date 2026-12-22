# Basler cameras, through pylon

What pylon and its camera emulator were measured to do on the laptop, by P0.05's spike, [`spikes/genicam-probe`](../../spikes/genicam-probe/README.md), on 2026-12-21. No Basler camera was attached: every figure is the emulator's. The spike's notes are [notes/P0.05.md](../notes/P0.05.md); [allied-vision.md](allied-vision.md) is the same for Vimba X.

## The SDK on the laptop

| | |
|---|---|
| pylon | 26.11.2.1, by its `VersionInfo.txt` |
| C library | `C:\Program Files\Basler\pylon\Runtime\x64\PylonC_v10.dll`, file version 10.1.4.1565 |
| Emulator's transport layer | `PylonCamEmu_v12_TL.dll`, 12.5.2.1565, in the same folder |
| Its version, at run time | PylonC has no function that gives it, so the probe reads the DLL's file version from its version resource |

**What pylon's installer set,** for the machine; the user's environment has none of it:

| Variable | Value |
|---|---|
| `PYLON_DEV_DIR` | `C:\Program Files\Basler\pylon\Development\` |
| `GENICAM_GENTL64_PATH` | Vimba X's `cti` folder, then `C:\Program Files\Basler\pylon\Runtime\x64\` |
| `GENICAM_GENTL32_PATH` | `C:\Program Files\Basler\pylon\Runtime\Win32\` |
| `Path` | includes `C:\Program Files\Basler\pylon\Runtime\x64\` |

`PYLON_CAMEMU` and `PYLON_ROOT` are set nowhere. A process started before pylon was installed, such as this session's app, has none of the three variables, though its `Path` may have pylon's folder.

## Loading

The probe looks for `PylonC_v10.dll` in this order, and loads the first it finds by its full path, with `LOAD_WITH_ALTERED_SEARCH_PATH`, so that pylon's own DLLs come from pylon's folder:

1. `TETERA_PYLON_LIBRARY`, the DLL's path. When it's set, it's the only place looked.
2. `Runtime\x64` beside the folder `PYLON_DEV_DIR` names: pylon's `Development` folder is its sibling.
3. `%ProgramFiles%\Basler\pylon\Runtime\x64`.
4. Each absolute folder on `PATH`, in order. A relative entry is skipped, and the current folder is never looked in, so a DLL dropped beside the program can't stand in for pylon's.

A folder named twice is tried once. **None of pylon's variables is needed** where pylon is installed in its default folder. Started with a bare environment, Windows' own folders on `PATH` and `ProgramFiles` set, the probe found pylon at step 3; with `PATH` holding pylon's folder and no `ProgramFiles`, at step 4.

When pylon isn't found, the probe says where it looked, and what named each place:

> pylon isn't installed: PylonC_v10.dll isn't at C:\nowhere\pylon\Runtime\x64\PylonC_v10.dll (PYLON_DEV_DIR), nor at C:\nowhere\Basler\pylon\Runtime\x64\PylonC_v10.dll (ProgramFiles), nor in any of the 3 folders on PATH. Install it from https://www.baslerweb.com/pylon, or set TETERA_PYLON_LIBRARY to the DLL's path

A DLL that won't load is refused with its path and Windows' reason. Pointed at pylon's 32-bit build:

> pylon at C:\Program Files\Basler\pylon\Runtime\Win32\PylonC_v10.dll can't be used: LoadLibraryExW failed: %1 is not a valid Win32 application. (os error 193)

pylon is initialised and terminated in pairs, counted, so a camera, its grabber and a count of cameras can overlap.

## Turning the emulator on

**`PYLON_CAMEMU` holds how many cameras to emulate.** pylon reads it when it initialises, so it must be in the process's environment before then: setting it for the user or the machine isn't needed, and a variable set in a shell reaches the programs that shell starts.

| `PYLON_CAMEMU` | Cameras |
|---|---|
| unset, or 0 | none |
| 1, 2, 4, 16, 100, 256 | as many |
| 300 | 256, the most |

The emulator also needs its transport layer, `PylonCamEmu_v12_TL.dll`, which pylon's installer puts beside PylonC when the emulator is chosen. It needs none of pylon's variables, `GENICAM_GENTL64_PATH` included: started with only `ProgramFiles` and `PYLON_CAMEMU` set, the probe found its camera. When there are no emulated cameras, the probe says why:

> pylon's simulated cameras are off: PYLON_CAMEMU isn't set. Set it to how many cameras to emulate, such as `$env:PYLON_CAMEMU = '2'` in PowerShell, before the process starts: pylon reads it when it initialises

It says so too when `PYLON_CAMEMU` isn't a count, or when the transport layer is missing.

**One model.** Every emulated camera is the same, numbered from `0815-0000`:

| | Device info | Node map |
|---|---|---|
| Model | `Emulation` | `DeviceModelName`: `CamEmu` |
| Serial number | `0815-0000`, `0815-0001`, … | no `DeviceSerialNumber` |
| Name | `Basler Emulation (0815-0000)` | |
| Device class | `BaslerCamEmu` | |
| Vendor | | `DeviceVendorName`: `Basler` |

So **the serial number comes from the device info,** not from a feature: the emulator has none. Real Basler cameras have `DeviceSerialNumber`, or `DeviceID` on older GigE ones.

## The emulated camera's features

Camera `0815-0000`, as it opens. A name it hasn't is absent. The values are pylon's text for them: it writes `Gain` as `0.000e+00`, and booleans as `0` and `1`.

| Feature | Type | Access | Value | Range or choices |
|---|---|---|---|---|
| `DeviceVendorName` | string | RO | Basler |  |
| `DeviceModelName` | string | RO | CamEmu |  |
| `DeviceSerialNumber` | absent | | | |
| `DeviceFirmwareVersion` | string | RO | 1.1 |  |
| `SensorWidth` | integer | RO | 4096 | 1024 to 32768, step 1 |
| `SensorHeight` | integer | RO | 4096 | 1040 to 32768, step 1 |
| `WidthMax` | integer | RW | 4096 | 1024 to 32768, step 1 |
| `HeightMax` | integer | RW | 4096 | 1040 to 32768, step 1 |
| `SensorPixelWidth` | absent | | | |
| `SensorPixelHeight` | absent | | | |
| `Width` | integer | RW | 1024 | 1 to 4096, step 1 |
| `Height` | integer | RW | 1040 | 1 to 4096, step 1 |
| `OffsetX` | integer | RW | 0 | 0 to 3072, step 1 |
| `OffsetY` | integer | RW | 0 | 0 to 3056, step 1 |
| `PixelFormat` | enumeration | RW | Mono8 | Mono8, Mono10, Mono12, Mono16, BGRA8Packed, BGR8Packed, RGB8Packed, RGB16Packed, BayerGR8, BayerRG8, BayerGB8, BayerBG8, BayerGR10, BayerRG10, BayerGB10, BayerBG10, BayerGR12, BayerRG12, BayerGB12, BayerBG12, BayerGR16, BayerRG16, BayerGB16, BayerBG16 |
| `PayloadSize` | integer | RW | 1064960 | 0 to 4294967295, step 1 |
| `BinningSelector` | absent | | | |
| `BinningHorizontalMode` | enumeration | RW | Sum | Sum, Average |
| `BinningHorizontal` | integer | RW | 1 | 1 to 4, step 1 |
| `BinningVerticalMode` | enumeration | RW | Sum | Sum, Average |
| `BinningVertical` | integer | RW | 1 | 1 to 4, step 1 |
| `ExposureMode` | enumeration | RW | Timed | Timed, TriggerWidth, TriggerControlled |
| `ExposureTime` | float | RW | 10000.0 | 1 to 10000000 us, no step given |
| `ExposureTimeAbs` | float | RW | 10000 | 100 to 3000000, no step given |
| `ExposureAuto` | enumeration | RW | Off | Off, Once, Continuous |
| `GainSelector` | absent | | | |
| `Gain` | float | RW | 0.000e+00 | 0 to 48.00000004350822 dB, no step given |
| `GainRaw` | integer | RW | 192 | 192 to 1023, step 1 |
| `GainAuto` | enumeration | RW | Off | Off, Once, Continuous |
| `BalanceRatioSelector` | absent | | | |
| `BalanceRatio` | absent | | | |
| `BalanceRatioAbs` | absent | | | |
| `BalanceWhiteAuto` | absent | | | |
| `AcquisitionMode` | enumeration | RW | SingleFrame | SingleFrame, Continuous |
| `AcquisitionStart` | command | — |  |  |
| `AcquisitionStop` | command | — |  |  |
| `AcquisitionFrameRateEnable` | boolean | RW | 1 |  |
| `AcquisitionFrameRate` | float | RW | 100.00 | 0.01 to 5000 Hz, no step given |
| `AcquisitionFrameRateAbs` | float | RW | 100 | 0.01 to 5000, no step given |
| `ResultingFrameRate` | absent | | | |
| `ResultingFrameRateAbs` | float | RO | 100 | -1.7976931348623157e308 to 1.7976931348623157e308, no step given |
| `DeviceLinkSpeed` | absent | | | |
| `DeviceLinkThroughputLimitMode` | enumeration | RW | On | On, Off |
| `DeviceLinkThroughputLimit` | integer | RW | 360000000 | 524288 to 419430400, step 1 |
| `TriggerSelector` | enumeration | RW | FrameStart | FrameBurstStart, FrameBurstEnd, FrameBurstActive, FrameStart, FrameEnd, FrameActive, ExposureStart, ExposureEnd, ExposureActive |
| `TriggerMode` | enumeration | RW | Off | Off, On |
| `TriggerSource` | enumeration | RW | Software | Software, Line1, Line2, Line3, SoftwareSignal1, SoftwareSignal2, SoftwareSignal3, PeriodicSignal1, Action1, Counter1Active, Counter1End, Counter1Start, Counter2Active, Counter2End, Counter2Start, Timer1Active, Timer1End, Timer2Active, Timer2End |
| `TriggerActivation` | enumeration | RW | RisingEdge | RisingEdge, FallingEdge, AnyEdge, LevelHigh, LevelLow |
| `TriggerSoftware` | command | WO |  |  |
| `ChunkModeActive` | boolean | RW | 0 |  |
| `ChunkSelector` | absent | | | |
| `ChunkEnable` | absent | | | |
| `GevTimestampTickFrequency` | absent | | | |
| `TimestampLatch` | absent | | | |
| `TimestampLatchValue` | absent | | | |
| `UserSetSelector` | enumeration | RW | Default | Default |
| `UserSetLoad` | command | RW |  |  |
| `TestImageSelector` | enumeration | RW | Testimage2 | Off, Testimage1, Testimage2 |
| `TestPattern` | absent | | | |
| `ImageFilename` | string | RW |  |  |
| `ImageFileMode` | enumeration | RW | Off | Off, On |

Its 94 features, by type, from the `Root` category:

- **boolean** (7): `AcquisitionFrameRateEnable`, `AcquisitionStatus`, `ChunkModeActive`, `LineInverter`, `ReverseX`, `ReverseY`, `UserOutputValue`
- **command** (7): `AcquisitionStart`, `AcquisitionStop`, `BslCenterX`, `BslCenterY`, `ForceFailedBuffer`, `TestEventGenerate`, `TriggerSoftware`
- **enumeration** (26): `AcquisitionMode`, `AcquisitionStatusSelector`, `BinningHorizontalMode`, `BinningVerticalMode`, `DeviceLinkThroughputLimitMode`, `DeviceTemperatureSelector`, `EventNotification`, `EventSelector`, `ExposureAuto`, `ExposureMode`, `GainAuto`, `ImageCompressionMode`, `ImageCompressionRateOption`, `ImageFileMode`, `LineMode`, `LineSelector`, `LineSource`, `PixelFormat`, `PixelSize`, `TestImageSelector`, `TriggerActivation`, `TriggerMode`, `TriggerSelector`, `TriggerSource`, `UserOutputSelector`, `UserSetSelector`
- **float** (10): `AcquisitionFrameRate`, `AcquisitionFrameRateAbs`, `BlackLevel`, `ExposureTime`, `ExposureTimeAbs`, `ExposureTimeBaseAbs`, `Gain`, `Gamma`, `ResultingFrameRateAbs`, `TriggerDelay`
- **integer** (29): `BinningHorizontal`, `BinningVertical`, `BslImageCompressionBCBDecompressedImageSize`, `DeviceDelayRegister`, `DeviceLinkThroughputLimit`, `DeviceSFNCVersionMajor`, `DeviceSFNCVersionMinor`, `DeviceSFNCVersionSubMinor`, `DigitalShift`, `ExposureTimeRaw`, `ForceFailedBufferCount`, `GainRaw`, `GevSCBWR`, `GevSCBWRA`, `GevSCFTD`, `GevSCPD`, `GevSCPSPacketSize`, `Height`, `HeightMax`, `OffsetX`, `OffsetY`, `PayloadSize`, `PixelDynamicRangeMax`, `PixelDynamicRangeMin`, `SensorHeight`, `SensorWidth`, `TestEventPayload`, `Width`, `WidthMax`
- **other** (7): `BslImageCompressionBCBDescriptor`, `EventExposureEnd`, `EventExposureEndFrameID`, `EventExposureEndTimestamp`, `EventTest`, `EventTestPayload`, `EventTestTimestamp`
- **string** (8): `DeviceFirmwareVersion`, `DeviceFirmwareVersionOverride`, `DeviceManufacturerInfo`, `DeviceModelName`, `DeviceUserID`, `DeviceVendorName`, `DeviceVersion`, `ImageFilename`

## Grabbing

30 s each, at the default size and at the largest, `Width` 4096 and `Height` 4096 once `OffsetX` and `OffsetY` are 0; continuous acquisition, 8 buffers, the default 10 ms exposure. The rate is from the first frame to the last; gaps are block IDs skipped; padding is the grab result's `PaddingX`.

| Format | Size | Frames | Rate (fps) | Data (MB/s) | Interval median / p99 / most (ms) | Gaps | Incomplete | Padding | Other builds |
|---|---|---|---|---|---|---|---|---|---|
| Mono8 | 1024 × 1040, its default | 2,736 | 91.20 | 97.1 | 10.9 / 12.4 / 12.9 | 0 | 0 | none | none |
| Mono8 | 4096 × 4096 | 2,310 | 77.01 | 1,292.0 | 12.9 / 15.2 / 19.7 | 0 | 0 | none | none |
| Mono12 | 4096 × 4096 | 2,189 | 73.01 | 2,449.9 | 13.7 / 17.1 / 22.2 | 0 | 0 | none | none |
| BayerRG8 | 4096 × 4096 | 2,279 | 75.97 | 1,274.5 | 13.1 / 16.1 / 20.7 | 0 | 0 | none | none |
| RGB8Packed | 4096 × 4096 | 1,995 | 66.52 | 3,348.2 | 14.9 / 19.3 / 26.3 | 0 | 0 | none | none |

Run at 23:05 to 23:08, with no other build running, by `tasklist`'s count of `rustc`, `cargo` and `link` before and after each run.

- **The rate is the host's, not a camera's.** `AcquisitionFrameRate`, 100 Hz with `AcquisitionFrameRateEnable` on, sets it: the emulator reached 91 fps at 100 Hz, and held 45.54 fps exactly when asked for 45.54. The exposure doesn't change it, nor does `DeviceLinkThroughputLimit` (below). At 4096 × 4096 the frames are copied as fast as the machine copies memory: 3.3 GB/s in RGB8Packed, which no link of a real camera carries.
- **No row padding:** `PaddingX` was 0 in every format, and each frame's bytes were its width × height × bytes per pixel, as `PayloadSize` said. Mono12 comes in 16 bits a pixel, RGB8Packed in 24.
- **Block IDs count every frame,** with no gap and none out of order. **Timestamps are all 0:** the emulator gives a grab result no time, so a driver tested on it can't map the camera's ticks to the clock.
- **The first frame came 20 to 37 ms** after the grab started.

## Checks

`genicam-probe pylon checks`, on 0815-0000 at its default size, at 23:14. Other builds weren't counted here; the rates are the host's, and match the default grab's above, which ran with none. Each check puts back what it changed.

- **Automatic exposure and gain never finish.** `ExposureAuto` and `GainAuto` take `Once` while grabbing, and still read `Once` 10 s later, as microscope found. A driver's wait for them must end on its timeout here.
- **The software trigger works.** With `TriggerSelector` `FrameStart`, `TriggerMode` `On` and `TriggerSource` `Software`, no frame came in the second before a trigger, and each of 5 `TriggerSoftware` commands gave one frame, 11 to 21 ms after it.
- **The exposure takes no time.** At exposures of 1, 10, 50, 100 and 200 ms the emulator ran at 90 to 92 fps, and `ResultingFrameRateAbs` read 100 at each.
- **`AcquisitionFrameRate` holds the rate:** asked for 45.544, it read 45.54 and gave 45.54 fps.
- **`DeviceLinkThroughputLimit` is taken and ignored:** set to 83,886,080 with its mode `On`, the emulator still ran at 91.3 fps, 97.2 MB/s.
- **While grabbing,** `ExposureTime` and `Gain` take a change; `PixelFormat` and `Width` are refused, with pylon's error `0xc2000001`. `Gain` written as 24.00000002175411 reads back as `2.400e+01`.
- **ROI:** `Width` and `Height` take 1 to 4096 in steps of 1, and `OffsetX` and `OffsetY` 0 to what is left of 4096. A 2048 × 2048 ROI at offset 1, 1 gave frames of that size at 90.3 fps: the rate doesn't depend on the size.
- **Binning does nothing.** `BinningHorizontal` and `BinningVertical` take 2, of 1 to 4, with modes `Sum` and `Average`, but `Width`, `WidthMax`, `Height` and `HeightMax` keep their values, and the frames stay 1024 × 1040.

## Our images

**The emulator shows an image of ours in place of its test image:** `ImageFilename` set to a BMP's full path, `ImageFileMode` `On` and `TestImageSelector` `Off`. Ours has eight grey bars, black to white, with a red, a green and a blue square on them, at the frame's size. Its mean colour in each eighth across, in each 8-bit format:

| Frame | Size | Mean colour of each eighth, left to right |
|---|---|---|
| Ours | 1024 × 1040 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| Mono8 | 1024 × 1040 | 0 0 0 · 38 38 38 · 71 71 71 · 113 113 113 · 146 146 146 · 169 169 169 · 202 202 202 · 255 255 255 |
| BGR8Packed | 1024 × 1040 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| RGB8Packed | 1024 × 1040 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| BayerGR8 | 512 × 520 | 0 0 0 · 53 33 33 · 86 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 200 200 221 · 255 255 255 |
| BayerRG8 | 512 × 520 | 0 0 0 · 53 33 33 · 86 66 66 · 100 120 99 · 133 154 133 · 167 167 188 · 200 200 221 · 255 255 255 |
| BayerGB8 | 512 × 520 | 0 0 0 · 53 33 33 · 87 66 66 · 100 120 100 · 133 154 133 · 167 167 187 · 199 200 221 · 255 255 255 |
| BayerBG8 | 512 × 520 | 0 0 0 · 54 33 33 · 87 66 66 · 99 120 100 · 133 154 133 · 166 167 187 · 199 200 221 · 255 255 255 |

The probe reads a Bayer frame as its 2 × 2 tiles, without interpolating, so those frames are half size. Every format carries our image the right way up and round, the RGB ones exactly, each Bayer order within 1 of ours, Mono8 as its brightness. So the simulated specimen can be shown through the emulator, in every format the driver will use. pylon's release notes say it also plays a folder of images in the order of their names; the spike didn't try that.

Its own test images: `Testimage2`, the default, is grey stripes across the diagonal, the same in every format.

## Faults it makes on request

- **Failed frames.** `ForceFailedBufferCount`, 1 to 1,024 and 100 by default, then the command `ForceFailedBuffer`: the next frames come failed. Asked for 3 while grabbing, the grab delivered 3 frames marked failed among the whole ones, and went on. The spike's gated test does the same with 2. This is how P2.04 can test a driver's incomplete frames on the emulator.
- **A removal.** The command `FirePnPCallback`, with `FirePnPCallbackValue` 0 or 1, runs the device's removal callback, once and at once. But the camera stays: 91 frames came in the second after, and its features still read. So it tests that a driver hears of a removal, not what happens when a camera goes.

## Sharing (plan §7.4)

`genicam-probe pylon share`, with `PYLON_CAMEMU` 2, on 0815-0000:

- **Each process has its own emulated cameras,** with the same serial numbers. Another process opened 0815-0000 and grabbed 91 frames a second while this one held it, grabbing, and again after this one closed it, and after a process holding it was killed.
- **In one process, a second open isn't refused, and breaks the first.** pylon opened 0815-0000 a second time. Once that second one was closed, the first's grab delivered nothing more, and stopping it failed with `0xc3000004`, an invalid stream grabber handle. So **two tests in one process mustn't open the same emulated camera,** and a driver must refuse a second open of a serial it holds: pylon won't.
- **Two cameras at once,** 0815-0000 and 0815-0001, opened in one process.

**`PYLON_CAMEMU`: 2 is enough** for the drivers' tests: tests in processes of their own can all use 0815-0000, and a test of two cameras at once has 0815-0001. Tests sharing a process each need a camera of their own, or to take turns. It needn't be set for the user or the machine at all: the tests' runner can set it for the processes it starts.

## What the emulator can't show (for P2.04)

- **A camera's timing.** Its frame period is `AcquisitionFrameRate`'s, less the host's overhead; the exposure takes no time; `ResultingFrameRateAbs` reads 100 whatever is set; the size doesn't change the rate.
- **Timestamps.** Every frame's is 0. A driver's mapping of the camera's ticks to the clock can't be tested here, only its fallback.
- **A link's limits.** It carried 3.3 GB/s, and ignores `DeviceLinkThroughputLimit`; it has no `DeviceLinkSpeed`.
- **Frames dropped under load.** Its block IDs never skipped, even at 3.3 GB/s; frames fail only when asked. A slow host slows it rather than losing frames.
- **A camera that goes.** `FirePnPCallback` runs the callback, but the camera keeps working.
- **Automatic exposure and gain,** which never finish; **binning,** which changes nothing; **white balance,** which it hasn't.
- **Chunks.** `ChunkModeActive` is there, but no `ChunkSelector` or `ChunkEnable`: no chunk timestamps or frame IDs.
- **A real sensor's sizes:** `WidthMax` and `HeightMax` are writable, from 1024 and 1040 up to 32,768, and it has no pixel size.

## The walk-through's † names, on the emulator

[The HAL's walk-through](../hal-walkthrough/camera.md) marks with † each name not yet seen on an SDK. Its pylon names, as the emulator has them:

| Where in the walk-through | Name | On the emulator |
|---|---|---|
| `modes` | `WidthMax` × `HeightMax`† | Present: 4096 × 4096. Writable on the emulator, so a driver should read them, never set them |
| `formats`, `max_fps` | `ResultingFrameRate`† | Absent. `ResultingFrameRateAbs` is there, read-only, but reads 100 whatever the exposure |
| `pixel_um` | `SensorPixelWidth`† | Absent, as is `SensorPixelHeight` |
| `roi` | `OffsetX`, `OffsetY`, `Width`, `Height`†, with increments | Present, each in steps of 1; an offset's most is what the size leaves |
| `white_balance` | `BalanceRatioSelector`†, `BalanceRatio`† | Absent |
| `frame_rate` | `AcquisitionFrameRateEnable`†, `AcquisitionFrameRate`† | Present: on by default, 0.01 to 5,000 Hz, held to the rate asked. `AcquisitionFrameRateAbs` too |
| `triggers` | `TriggerSource` `Software`†, `TriggerSoftware`† | Present: one frame for each trigger, none without |
| `roi`, setting it | `Width`, `Height`, `OffsetX`, `OffsetY`† in an order that keeps each in range | The offsets' ranges shrink as the size grows, as SFNC says |
| `trigger` | `TriggerSoftware`† | As above |
| Timestamps | `ChunkTimestamp`† | Absent: the emulator gives no chunks, and the grab result's timestamp is 0 |
| Dropped frames | `FrameID`† | pylon's grab result carries a block ID, which counts every frame |

Names the walk-through gives without †, which the emulator answers otherwise:

- **`DeviceModelName` reads `CamEmu`, and there's no `DeviceSerialNumber`.** The model `Emulation` and the serial `0815-0000` that the walk-through quotes are the device info's. A driver should take both from the device info.
- **`ExposureTime` and `ExposureTimeAbs` are both there,** 1 to 10,000,000 µs and 100 to 3,000,000. PylonC gives no increment for a float.
- **`Gain`** is 0 to 48 dB, and `GainRaw` 192 to 1023.
- **`AcquisitionMode` is `SingleFrame` by default:** a driver that streams must set `Continuous`, as microscope did.

## What the HAL's draft lacks, from pylon (for P0.14)

- **Binning's mode.** pylon offers `BinningHorizontalMode` and `BinningVerticalMode`, `Sum` or `Average`, which differ fourfold in brightness at 2 × 2. `Binning` has only its factors, so which one a driver sets is unsaid.
- **BGR formats.** pylon offers `BGR8Packed` and `BGRA8Packed` beside `RGB8Packed`; core's `PixelFormat` has `Rgb8` and `Rgba8` only. A driver can choose `RGB8Packed`, which the emulator and most colour cameras offer.
- **A tick rate for timestamps,** or a way to say there are none: the emulator gives 0, and no `GevTimestampTickFrequency`.
- **`max_fps` as the walk-through gets it.** There is no `ResultingFrameRate` to read at the shortest exposure; on the emulator, only `AcquisitionFrameRate`'s most, 5,000 Hz, which means nothing.
- **Text values.** pylon writes a feature's value in its own form, `0.000e+00` or `1`, which a driver reading text must parse. PylonC's typed calls for integers, floats and booleans avoid it.

Microscope's driver is the start for P2.04; the spike's `pylon.rs` adds the node walk, every frame delivered with its status, the removal callback and the emulator's check.
