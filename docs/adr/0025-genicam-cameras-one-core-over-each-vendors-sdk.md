# ADR-0025: GenICam cameras: one core over each vendor's SDK

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.03
- **Amended:** 2026-12-27, by P0.01, after P2.04 and P2.05 (#128 and #129): what each driver decided over its SDK, under *pylon's driver* and *Vimba X's driver*; and `ResultingFrameRateAbs`, which only a real Basler camera can check.
- **Amended:** 2026-12-27, by P2.27 ([ADR-0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md)), from what P2.26 found on the Alvium 1800 U-507m: what the camera can do is read again once a vendor feature changes it; what it keeps through its power is read-only; a sink slow to return loses the camera's frames; its stamps drift; and, under *Vimba X's driver*, `NotImplemented`, another process refused, and no wait for `UserSetLoad` or a software trigger.

## Context

M2 drives two makes of camera through their vendors' SDKs: Basler's through pylon (P2.04) and Allied Vision's through Vimba X (P2.05). Both speak GenICam. Each lists its cameras with their serial numbers, opens one, reads and writes its features by their standard names (SFNC), and streams into buffers queued to a grabber. Only their calls differ.

microscope wrote one camera over a trait each SDK implemented (its ADR-0044). Its features were text, its frames came to a callback, and a watchdog opened the camera again after 5 s without a frame, and again every 5 s until it was back. It used `ExposureTimeAbs` where `ExposureTime` wasn't there. It set `AcquisitionMode` to `Continuous` and `TriggerMode` to `Off` before grabbing, and it turned off a setting run `Once` that hadn't finished after 10 s.

P0.05's spike found what the simulated cameras do (`docs/hardware/basler.md`, `docs/hardware/allied-vision.md`):

- **pylon's emulator:**
  - it starts in `SingleFrame`, and has `ExposureTimeAbs` beside `ExposureTime`;
  - it has no `ResultingFrameRate`, only a `ResultingFrameRateAbs` that reads 100 whatever is set;
  - it stamps every frame 0 and has no `GevTimestampTickFrequency`;
  - pylon doesn't refuse a second open of a camera in one process, and closing the second breaks the first's grab.
- **Vimba X's simulator:**
  - it has no `ResultingFrameRate` either;
  - it stamps frames in nanoseconds;
  - it refuses a second open with `InUse`;
  - it offers packed formats, such as `Mono12p`, and `BGR8`.

P0.14 left three things for M2's drivers (ADR-0008): packed formats unpacked and BGR offered as RGB, frames stamped truly, and a second open refused. `tetera-genicam` is in layer 2 and may have no unsafe code. The vendors' crates call the C APIs.

## Decision

### The SDK's trait

- **`GenicamSdk`** is an SDK loaded and started: `name`, `cameras`, and `open(camera, lost)`.
- **`GenicamDevice`** is an opened camera:
  - `names`, `feature(name)` (its type, its range now, and whether it reads and writes now), `get`, `set` and `execute`, by GenICam name;
  - `tick_hz`, its timestamps' rate where the SDK knows it;
  - `grab(buffers, deliver)`.
- **Values are typed** (`FeatureValue`): integers, floats, enumerations by their entries' names, booleans and text. Vimba X's calls are typed. pylon's read and write text, but GenApi gives each node's type, so P2.04 converts in one place. The core needs the types and ranges anyway, to map them to the HAL.
- **A grab** goes into buffers the vendor's driver allocates. Each frame is lent to `deliver` for the call, and the buffer is queued again once the call returns. A frame (`Grabbed`) carries:
  - its size, its pixel format's PFNC code and its rows' padding;
  - the camera's frame number and timestamp, where it gives them;
  - whether it came whole.

  A grab that fails says so once (`Delivery::Failed`) and delivers nothing more. `Grabbing::stop` returns only once no delivery is running.
- **`Lost`** is what the SDK calls when it finds the camera gone, from any thread: pylon's device-removal callback, Vimba X's discovery event. It never blocks.

### The camera: `GenicamCamera`, the HAL's `Camera`

- **Opened by its serial number,** or by the SDK's ID for it, or the first the SDK finds. A serial it doesn't find is `NotFound`, which names the cameras it does.
- **Once in this process.** A registry holds each open camera's key until it drops: its serial number, as every SDK that reaches it gives the same one (Vimba X reaches Basler's GigE cameras too), or the SDK's ID without one. A second open is `Busy` before the SDK is asked.
- **Put as the core drives it,** as it opens and each time it opens again:
  - every trigger off, and acquisition `Continuous`;
  - the exposure `Timed`, and nothing automatic;
  - the gain over all its channels;
  - no reversing and no chunks;
  - binning and decimation 1, the offsets 0, and the whole sensor read.
- **What it can do is read as it opens,** with each format it carries set in turn: the sizes and their steps, the exposures, and the fastest frame rate. It looks for the names SFNC gives and the older ones GigE Vision cameras still have: `ExposureTimeAbs`, `AcquisitionFrameRateAbs`, `ResultingFrameRateAbs`, `GainAbs`, `BalanceRatioAbs`.
  - **The fastest rate** is `ResultingFrameRate` at the least exposure. Without it, it is `AcquisitionFrameRate`'s most, and without that, the least exposure's.
  - **The gain** is the HAL's only where it is a `Gain` or `GainAbs` in dB that writes. A gain in the camera's own units is a vendor feature (ADR-0008).
  - **Binning** offers the factors up to 4 at which the whole frame, binned, reads in every format, with the modes both axes offer. A camera that names no mode is taken to sum, as SFNC's binning does by default.
  - **A software trigger** is offered where `FrameStart` can be triggered from software.
  - **Read again once a vendor feature changes it** (ADR-0038): at once after a set while stopped, if the feature reads back changed; as the stream stops, after a set while streaming; and as the camera opens again, if a read was owed. A configuration it no longer takes is fitted to it, written, and said as `Configured`.
- **A configuration is written in an order every camera takes,** and only what changes:
  1. the format, the binning and the region, the offsets at 0 while the size changes;
  2. then the trigger;
  3. then the exposure, its automatic setting off while it is written;
  4. then the gain, the white balance and the frame rate.

  A new layout writes the exposure, the gain and a held frame rate again, as their ranges hang on it. A configuration the camera refuses is put back as it was.
- **Pixel formats.** Each HAL format is carried by one of the camera's. Where two carry it, the core chooses:
  1. the fewer bits on the wire, as packing is what lets a camera go faster;
  2. then RGB as it comes over BGR;
  3. then the PFNC name over the older one.

  PFNC's packed formats (`Mono10p`, `Mono12p`) and GigE Vision's (`Mono12Packed`) are unpacked into 16-bit words. `BGR8` and `BGRA8` are swapped. A row's padding is left behind.
- **Frames** are copied out of the SDK's buffer at once, into a frame of the core's pool. So a buffer goes back as soon as its frame is copied, and a sink that keeps its frames loses frames from the pool, said as `Dropped`, never the SDK's buffers. A sink slow to return loses the camera's frames: the core calls it on the SDK's thread, so the SDK, out of buffers, loses the frames that come meanwhile, counted from the gaps as `Missed`, and as `Broken` when incomplete (P2.26). A frame incomplete or of the wrong size is dropped and said. Frames the link lost are counted from the gaps in the camera's numbers.
- **Stamps** come from the camera's ticks where it has them: the SDK's rate (Vimba X's are nanoseconds), or else `GevTimestampTickFrequency`. They are mapped to the clock once, at the grab's first frame, so they drift as the camera's clock does: about 40 ppm on the Alvium, 144 ms an hour (ADR-0038). Where the camera stamps nothing, or stamps 0, a frame is stamped at its arrival, less its exposure and readout. A stamp never goes back, and the capabilities say which kind the camera gives (`Stamps`).
- **Vendor features** are the camera's other features: each that reads, of a type the HAL has, whose value its own schema takes, less those the core drives. What the camera keeps through its power is read-only, and the drivers refuse to set it or run its commands (`kept`, ADR-0038). A text whose longest the SDK doesn't give is read-only. A feature that refuses a write while the camera streams is marked so (`while_streaming`). Each one set is set again, in order, on a camera opened again.
- **Automatic settings.** A setting run `Once` is read back every 100 ms while frames come. Once the camera turns it off, the core reads back what it chose and says `Settled`. One still running after 10 s of frames is turned off by the core, as pylon's emulator never finishes. `Continuous` is read back the same way and never settles.

### The keeper

- **A thread of its own** watches each camera.
  - **Its time:** every wait is on the camera's `Clock`, and every deadline is reckoned from a time it recorded. So a test on a `ManualClock` knows each deadline, and moves the clock to it.
  - **Asleep:** with nothing due, it waits for a poke, not on the clock. A stream that waits for its software trigger is the exception: the keeper waits on the clock with no deadline until the trigger pokes it, so that a test sees it wait before it triggers.
- **A stream has gone silent** after `stall_after` (5 s) beyond two frames' time with no frame, counted from its last frame or its start. On a software trigger, it is counted from a trigger whose frame hasn't come, and with no trigger outstanding, nothing is late.
- **A camera has gone** when the SDK says so, its grab fails, or its stream is silent.
  - **Said once:** it is `Disconnected`, with why, and its grab is stopped and the camera closed.
  - **Its stream stays on,** for when it is back.
  - **Meanwhile:** every call that needs the camera is `Hardware`, and its capabilities and configuration answer as they were.
  - **Stale news:** each try at opening the camera is numbered, and the SDK's news of any but the latest is ignored, as a removal callback may come once the camera is open again.
- **It is looked for at once, then every `retry_every` (5 s),** and opened once it answers:
  1. put as the core drives it;
  2. its configuration written again, and its vendor features set again;
  3. a stream that was on started again, into the same sink;
  4. then `Reconnected`.

  A vendor feature that won't set again is an `Error` event, and the rest go on.

### The loader

- **`Search` finds an SDK's C library,** in P0.05's order:
  1. `TETERA_PYLON_LIBRARY` or `TETERA_VIMBA_LIBRARY`, which replaces the search;
  2. the SDK's own variable, `PYLON_DEV_DIR` or `VIMBA_X_HOME`;
  3. its folder under `ProgramW6432`, or `ProgramFiles` where that isn't set;
  4. each folder on `PATH`, skipping relative ones.
- **`Search::load`** calls the vendor crate's `open` with each path that holds the file, by its full path, and keeps the first that loads. A library not found says where it looked and where to get the SDK.
- **`one_at_a_time`** serializes starting and stopping an SDK, as pylon and Vimba X started together can miss each other's cameras.

### The fake

`FakeSdk` is an SDK with one camera that isn't there, on any clock, in four shapes: one with every standard feature, one like pylon's emulator, one like Vimba X's simulator, and an older GigE Vision camera. Each sample's value is a function of its site and channel (`fake::pattern`), so a test can check a region, a binning and a format. Every fault is raised on demand:

- **the camera:** unplugged (said or not), back, failing to open, refusing a feature;
- **its stream:** silent, failing, refusing to grab;
- **its frames:** incomplete, the wrong size, numbers skipped, late, or stamped 0;
- **its automatic settings:** never settling;
- **the SDK's news:** a loss said late, of the camera's first opening.

### pylon's driver (P2.04)

`tetera-pylon`, on pylon's C API, `PylonC_v10.dll`:

- **Loaded once in the process,** and kept: pylon is initialised and terminated in pairs, one SDK starting at a time (`one_at_a_time`).
- **Values:** numbers and booleans go through GenApi's typed calls, and enumerations and strings by text, so that pylon's own formats of numbers never reach the core.
- **A string's longest** is its register's length, where the string is a register (`GenApiRegisterGetLength`). One that isn't, as the emulator's `DeviceUserID` and `ImageFilename` aren't, has none, so the core makes it read-only.
- **A camera is held once in the process by the SDK,** as well as by the core's registry. pylon opens a camera a second time without a word, and closing the second breaks the first's grab, so `PylonSdk` refuses a second open with `Busy` too.
- **`Lost`** is pylon's removal callback, found by its device's handle. It is unregistered as the device closes, before the camera's place is given up. A fault never holds a camera open, so the core finds it again at the keeper's first look.
- **A software trigger waits until the camera waits for one** (`AcquisitionStatus` at `FrameTriggerWait`), as pylon's own instant camera waits (`WaitForFrameTriggerReady`). A camera drops a trigger it isn't waiting for, as the emulator drops one that comes as its stream starts. It waits on the device's clock, up to 5 s beyond the exposure, and then it's a `Timeout`.
- **Timestamps:** a USB3 Vision camera's ticks are nanoseconds, by its device class. A GigE camera's rate is its `GevTimestampTickFrequency`, which the core reads. The emulator stamps 0, so its frames are stamped as they arrive.
- **The provider `pylon`** has two settings: `serial`, the first camera when empty; and `device_class`, any class when empty. A configuration and a test can keep to the emulator's cameras, `BaslerCamEmu`, and never open a real one.
- **The emulator:** pylon reads `PYLON_CAMEMU` as it starts. `FirePnPCallback` calls the removal callback, and the camera stays in pylon's list. A failed buffer comes as a grab result that isn't `Grabbed`, empty, and the block IDs count on.

### Vimba X's driver (P2.05)

`tetera-vimba`, on Vimba X's C API, `VmbC.dll`:

- **One session a process:**
  - **Startup:** `VmbStartup` runs once, with `VmbC.xml`'s transport layers or with a transport layer's file or folder in their place. The session is shared while anything holds it.
  - **Refused starts:** a start with other transport layers is `Busy`.
  - **Shutdown:** `VmbShutdown` runs with the last holder's drop, and a start waits for it to have returned.
- **The provider `vimba`** has two settings: `serial`, which also takes Vimba X's ID for a camera; and `transport_layers`, the file or folder to start Vimba X with. With it a server starts Vimba X with the simulator's transport layer alone, and `VmbC.xml` is never edited.
- **A camera lost** is VmbC's camera discovery event, `Missing` or `Unreachable`, on VmbC's own handle. There is one callback a session, registered with the first camera opened and unregistered with the last, as VmbC keys a callback by its handle, its event and its function. A camera found again is left to the core, which opens it again by itself.
- **`InUse` is `Busy`,** for a second open in the process through another `Vimba`. The core's registry refuses one through the core before VmbC is asked. Another process is refused a camera this one holds over USB, as `Busy`, VmbC's `InUse`, while this one's stream goes on (P2.26, on the Alvium). Vimba X's simulator let another process open it: `SynchronizeOpenState` didn't keep two apart there (allied-vision.md).
- **`NotImplemented` is a feature the camera hasn't,** as `NotFound` is: a real camera's description has features its model doesn't implement, as the mono Alvium's has the white balance's (P2.26).
- **No wait for `UserSetLoad` or a software trigger** on the Alvium: VmbC returns from `UserSetLoad` once the set has loaded, after about 153 ms, and `VmbFeatureCommandIsDone` says done at its first asking; a trigger just after the stream starts gives its frame (P2.26).
- **`tick_hz` is nanoseconds,** unless the camera has `GevTimestampTickFrequency`, which the core reads.
- **The grab owns its frames:** they are freed only once VmbC has revoked them. Where VmbC refuses to end the capture or to revoke them, they are left to it, never freed. A frame that can't be queued again fails the grab, once.
- **A text's longest** is `VmbFeatureStringMaxlengthQuery`'s.
- **A camera's maker is empty** in its listing, as VmbC's camera info doesn't name it.
- **The simulator** has no gain, binning, automatic settings or faults, and can't lose a camera. Those paths are tested on a fake of VmbC's calls over the core's fake cameras.

## Consequences

- **P2.04 and P2.05 write their SDK's calls and nothing more:** the two traits over their C API, loading through `Search`, and their tests behind their variables.
- **The HAL's camera suite passes on each of the fake's four shapes,** on the system clock. The keeper's paths are tested on a `ManualClock`, to the nanosecond.
- **A camera is opened once in this process,** whichever SDK reaches it. Two tests can't share a simulated camera; each needs one of its own, as P0.05 found.
- **Each frame is copied once,** out of the SDK's buffer, while it is unpacked or swapped. A zero-copy path, the sink lent the SDK's buffer, would hold the SDK's buffers for as long as a sink keeps a frame.
- **A camera gone is never given up.** It is looked for every 5 s, until it is back or the camera drops.
- **A camera that goes while it isn't streaming,** and whose SDK says nothing, is found only by its next stream's silence. A call that fails meanwhile answers `Hardware`, and isn't taken as the camera gone.
- **`ResultingFrameRateAbs` is trusted** where `ResultingFrameRate` isn't there, though pylon's emulator's reads 100 whatever is set. A real camera's should say its rate. P2.04 had only the emulator, so a phase with a real Basler camera checks one (P2.04's notes).

## Alternatives considered

- **Feature values as text,** as microscope's trait had, and as ADR-0008 expected inside `GenicamSdk`. The core would parse numbers each SDK formatted, and lose a float's last digits and a type's distinctions. Typed values cost pylon one conversion, by the node's type.
- **A driver per vendor,** with the mapping and the keeper written twice: what ADR-0044 replaced in microscope.
- **The SDK's buffers lent to the sink:** no copy, but a sink that keeps frames would starve the grabber, and a packed or BGR frame must be converted anyway.
- **Each SDK's removal callback alone, without a watchdog:** a camera can stop sending without going, and not every SDK says when one goes, as TUCam doesn't (ADR-0008). A watchdog on the frames covers every SDK, and a camera that stops sending for any reason.
- **A keeper that polls on the clock** every 100 ms whatever is due: simpler, but a waiter at all times on a `ManualClock`, and a test couldn't tell when each deadline fell.
- **A process-wide refusal left to each SDK:** Vimba X refuses a second open, but pylon breaks the first. One registry in the core refuses both, the same way.
