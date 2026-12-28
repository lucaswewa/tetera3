# ADR-0038: The camera's contract, as a real camera keeps it

- **Status:** Accepted
- **Date:** 2026-12-27
- **Phase:** P2.27
- **Amends:** ADR-0008, ADR-0025, ADR-0029, ADR-0035 and ADR-0037, as decision 10 says.

## Context

- **P2.26 checked the GenICam core on a real camera,** Allied Vision's Alvium 1800 U-507m, through Vimba X ([its findings](../notes/P2.26.md#findings-for-the-core)). The camera did three things the HAL's docs didn't allow for:
  - **The frame in flight as a live change landed** kept the old exposure, and the core labelled it with the new one. A new gain, which the camera applies at readout, reached the frame being exposed.
  - **A vendor feature changed the capabilities.** `DeviceLinkThroughputLimit`, halved, changed every format's least exposure, its step and its fastest rate: Mono8's from 27.232 µs, in steps of 13.495, at 34.94 fps, to 38.384 µs, in steps of 24.646, at 19.21. The core had read them once, as the camera opened.
  - **The core offered as writable what the camera keeps through its power:** `DeviceUserID`, `UserSetDefault` and `CorrectionSetDefault`.
- **Its stamps drift** from the laptop's clock, by about 40 ppm. The core maps them once, at a stream's first frame, so a stream's `exposure_start` drifts by about 144 ms an hour.
- **The extension API freezes at 1.0 with Checkpoint B** (ADR-0035). Docs that promised less, written after the freeze, would weaken what 1.0 promised. So they go in before it, as plan §7.5 has a frozen interface's change, and the core keeps them.
- **Nothing here changes a type, a signature or a variant.** The HAL's docs change, and the core's behaviour under them.

## Decision

### Live changes

1. **A change while streaming reaches the frames whose exposure begins after `configure` returns.** They have the new settings, and are labelled so. A frame whose exposure began before may have either, and its labels may say either: an exposure keeps the value it began with, while a gain, applied at readout, can reach the frame being exposed. `Camera::configure` says so, and `FrameMeta`'s `exposure` and `gain` point to it. Which frames those are goes by `exposure_start`, as near as the camera's `Stamps` place each exposure.
   - *Why:* it is what a camera keeps without reading its frames' chunks. The core labels each frame with what it wrote last, so it labelled the frame in flight with an exposure the frame didn't have. The rule held for all 38 frames P2.26 recorded across four writes, each frame judged by its stamp against the camera's clock, latched around each write.
   - *Its limits:* one camera, four writes, one frame in flight each time. A stream at a shorter exposure has more frames in flight, which the second clause covers. A client judging by `exposure_start` sees the boundary blurred by the mapping's error.
   - **The contract's suite checks it:** each frame after a live change of the exposure is labelled with the exposure before or after it, until the first labelled after.

### What a camera can do

2. **Setting a vendor feature can change the capabilities.** `Camera::capabilities` gives what the camera can do now. A client that keeps them reads them again after `FeatureSet` and after `Configured`:
   - a camera answers with what it can do since the feature was set;
   - one that can read them again only while stopped answers as before until its stream stops, then reads them again, and says `Configured` if they changed;
   - a configuration they no longer take is fitted to them, and said as `Configured`.

   `FeatureSet` and `set_feature` say the capabilities may have changed. `Configured` is said too once a camera has read them again and they, or the configuration they take, changed. The contract's suite checks, after each vendor feature it sets, that the camera's configuration is one its capabilities take.
3. **The GenICam core reads them again** as it read them at open, setting each format in turn:
   - **after a vendor feature set while stopped,** before it says `FeatureSet`, if the feature reads back changed. A set to the value it has reads nothing again;
   - **after one set while streaming, as the stream stops,** as it can't set each format in turn while frames come. The Alvium takes the throughput limit only while stopped, and the core answers a set of it while streaming as `Busy`;
   - **as it opens the camera again,** if a read was owed, or a vendor feature wasn't set again.

   A configuration they no longer take is fitted to them: each value brought within its range, a setting no longer offered let go, one now offered given, and a format gone replaced by the default. Then it is written, and said as `Configured`. A read that fails puts the camera back as it was, and leaves the feature set: `set_feature` fails, saying the feature was set and what failed after, and the stream's stop says it as an `Error` event. It is tried again at the next set, the next stop, or as the camera opens again.
   - *Why:* only the core knows when a feature has been written, and reading each format costs what it costs at open, after a write that's rare. Reading again only what a write changed needs the SDK to say so, which VmbC 1.3.2 doesn't, so it waits for a 1.x (decision 8).
   - **What it can do is a lock of its own,** taken only to read it or to put another in its place, with nothing taken while it is held. It changes only while the camera's link is held.
4. **The callers that keep the capabilities ask again:**
   - **the camera's Thing** asks the camera each time, for its `capabilities` property and its manual panel, and says that `feature_set` means both are to be read again;
   - **the app** reads both again on `feature_set`, as on `configured`;
   - **a library's camera** asks the library each time, through ABI 1's `camera.capabilities`, which it had: a call the HAL can't fail, so a failed one answers the last value it gave (ADR-0037, decision 6);
   - **a run's camera in a library** asks the host at each call, through `camera.capabilities`, a call added to a run's JSON before the freeze closed, as the orchestrator decided: a run's camera implements `Camera`, so the contract holds for it too. It needs no permission, as the capabilities lent at the run's start need none. An answer that fails gives the last it had: the lent, or the last answered.
     - *Why at each call,* not after the run's own sets alone: it is one call of JSON, as the camera's configuration already is at each call, beside a frame's megabytes; it keeps no record of what the run set; and it answers what the camera can do now, whoever changed it.
     - **What a run's camera still isn't told:** a change, its own or another client's, as it happens. A run's devices' events don't cross until a 1.x gives runs theirs (decision 8), so a run sees another client's change during it only as it next asks.

### What a camera keeps

5. **The core offers read-only what outlives the camera's power, and runs none of the commands that write it.** The list is the core's, `tetera_genicam::kept`, by SFNC's names, from SFNC and from P2.26's reading of the Alvium's 299 features:
   - **values the camera reads as it powers up:** `UserSetDefault`, and the older `UserSetDefaultSelector`; `CorrectionSetDefault`; and GigE Vision's persistent address, its mask and its gateway, and how the camera takes an address;
   - **a value kept by its purpose:** `DeviceUserID`, an identifier the user programs;
   - **commands that write the camera's own memory:** `UserSetSave`, `LUTSaveAll`, `LensShadingSaveAll`, `FileOperationExecute`, `SequencerSetSave` and `SequencerConfigurationReset`.

   The core lists each value as a read-only vendor feature, its help saying why. pylon's and Vimba X's drivers refuse to set a value of the list, or run a command of it, before their SDK is asked, as `InvalidArgument`: "DeviceUserID is kept by the camera through its power, so Tetera doesn't set it". So nothing in Tetera reaches them, through the HAL's vendor features or through a driver's own `execute`.
   - *Why:* a setting that outlives the camera's power outlives the instrument's configuration. The next session, or another program, would find the camera changed, and nothing in Tetera's configuration would say so.
   - **Not kept:** the selectors, as `UserSetSelector`, keep nothing; their commands do. `UserSetLoad`, `DeviceReset` and the counters' resets load or reset what is there.
   - **The HAL's fake and the core's fake keep nothing,** so what a camera would keep, they set as anything else.

### Stamps

6. **`Stamps::Camera` drifts as the camera's clock does.** The driver maps a camera's ticks to the clock once, at a stream's start, keeping the camera's spacing: on the Alvium, about 40 ppm, 144 ms an hour. `Stamps::Camera`'s docs say so.

### The version

7. **The version stays 1.0.0.** Nothing an extension builds against changes: no type, signature or variant (ADR-0035, decision 3). A client that kept the capabilities still builds, and reads them again to stay right. The run's new call is the ABI's own JSON, whose `Request` is the crate's alone, so no table, layout or Rust signature changes; and no library outside the repository was built for 1.0 before it.

### What a 1.x may add

8. **These are additions, and none changes the API:**
   - **A frame's exposure labelled from the camera's chunk,** `ChunkExposureTime`, where it sends one: it was right for every frame P2.26 recorded. The core turns the chunks on as it prepares the camera, as the Alvium takes them only while stopped, and each driver reads them as a frame comes: `tetera-genicam`, `tetera-vimba` and `tetera-pylon`. `Grabbed` is the drivers' trait, not the extensions'. The gain keeps decision 1's second clause: the Alvium's gain chunk is a frame behind the pixels when a write lands during an exposure.
   - **Stamps mapped to the clock as frames come,** fitted over many frames, so that they don't drift and no one frame's error sets the anchor. `Stamps::Camera` stays as it is.
   - **A run's device events,** so that a run is told of a change in what its camera can do as it happens (ADR-0035, decision 10).
   - **Reading again only what a write changed,** where the SDK says which features a write invalidates, as Vimba X's `VmbFeatureInvalidationRegister` would; and the current format's figures read at once, on a camera that takes such a feature while streaming.

### Not done

9. **The core doesn't drive the throughput limit,** leaving it as the camera's default user set has it. That would mend one feature on one camera, and take a setting from users: its mode off gives the 10- and 12-bit formats Mono8's rate. Nor is there an event of its own saying the capabilities changed: `FeatureSet` and `Configured` come already.

### The ADRs it amends

10. **Each one's Amended line names what changed:**
    - **ADR-0008:** *Live changes* take decision 1's rule; the capabilities may change with a vendor feature (decision 2); what the camera keeps is offered read-only (decision 5); `Stamps::Camera` drifts (decision 6).
    - **ADR-0025:**
      - *What it can do* is read again (decision 3), and *Vendor features* offer what the camera keeps read-only (decision 5);
      - *Frames:* a sink slow to return loses the camera's frames, not the pool's, as P2.26 found;
      - *Stamps* drift (decision 6);
      - *Vimba X's driver,* from P2.26: `NotImplemented` is a feature the camera hasn't; another process is refused a camera this one holds; `UserSetLoad` and a software trigger need no wait.
    - **ADR-0029,** rule 12: a run's calls gain `camera.capabilities`, which needs no permission (decision 4).
    - **ADR-0035:** decision 10's additions take decision 8's, decision 11's calls take `camera.capabilities` (decision 4), and the version stays 1.0.0 (decision 7).
    - **ADR-0037,** decision 6: a camera's capabilities are asked each time (decision 4).

## Consequences

- **A client that keeps the capabilities** reads them again after `feature_set`, as the app does; the camera's Thing, a library's camera and a run's camera ask each time. One that doesn't may offer what the camera no longer takes: its `configure` is then refused, naming the setting.
- **A vendor feature set to a new value while stopped** costs what reading the capabilities costs at open. One set to the value it has costs nothing more.
- **The frame in flight is uncertain** to whoever reads a frame's exposure, until a 1.x labels it from its chunk. A client that needs every frame exact takes the frames whose exposure began after `configure` returned, or stops the stream to change it.
- **The kept list grows** as cameras show more: a vendor's own name for a kept setting is added to it, with where it came from.
- **A stream's times drift,** about 144 ms an hour on the Alvium, until stamps are mapped as frames come.

## Alternatives considered

- **Labelling each frame from the camera's chunks now,** P2.26's option B. Rejected for 1.0: it reaches three crates, and the gain's chunk is wrong when a write lands during an exposure, so the rule's second clause stays for the gain anyway. It comes in a 1.x, for the exposure.
- **Labelling from the camera's clock,** latched before and after each live write: P2.26's option C. Rejected: a frame between the latches stays uncertain, and what a stamp marks is each vendor's own.
- **Reading the capabilities again at each `capabilities()`.** Rejected: a read sets each format in turn, which needs the camera stopped and takes as long as at open.
- **Refusing the vendor features that change the capabilities.** Rejected: the camera alone knows which do, and the throughput limit is a setting users want.
- **Leaving the kept settings out** rather than offering them read-only. Rejected: their values tell about the camera, as its name and the user set it loads, and reading them changes nothing.
