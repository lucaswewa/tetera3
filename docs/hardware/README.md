# The devices, measured

What each device and its SDK were measured to do on this laptop, one file for each, by M0's spikes, and the Alvium by P2.26. Each file says what its spike ran, when, and on what, and what its simulator can't show. The HAL's walk-throughs, [camera.md](../hal-walkthrough/camera.md) and [stage.md](../hal-walkthrough/stage.md), map the HAL to these files; the drivers in M2 start from them.

| File | Device | Measured on | Phase | State |
|---|---|---|---|---|
| [basler.md](basler.md) | Basler cameras, through pylon | pylon's camera emulator; no Basler camera attached | P0.05 | Measured, 2026-12-21 |
| [allied-vision.md](allied-vision.md) | Allied Vision cameras, through Vimba X | Vimba X's Camera Simulator; and from 2026-12-27 an Alvium 1800 U-507m, serial 01494, on USB, in the MIChrome 20's place by the owner's word | P0.05; P2.26 for the Alvium | Measured, 2026-12-21; the Alvium, 2026-12-27 |
| `tucsen.md` | The Tucsen MIChrome 20, through TUCam | The camera | P0.04 | Waits for the camera to be attached (the owner's word, 2026-12-21). Until then, Tetera's `docs/hardware.md` at `407aeb6`, measured in WSL on the instrument PC, is what the HAL was checked against |
| `host.md` | The laptop: its USB controllers and sockets, GPU, disk and memory | The laptop | P0.04 | Waits with it |
| [grblhal.md](grblhal.md) | The stage's grblHAL controller | grblHAL's simulator, which the orchestrator built for Windows on the owner's word, and grblHAL's documentation; no controller attached | P0.06 | Recorded on the simulator, 2026-12-27: the documentation read on 2026-12-21, and the stage checked against it by P0.14; then a session on the simulator, whose findings call for no change to the HAL, and P2.07's stage on it, which answered the walk-through's eight checks there, a test for each. The simulator has no limit switches, so its homing always fails, and where homing ends waits for a real stage. Corrected by P2.28, 2026-12-28: with homing off, `home` unlocks the stage where it stands |

**What M3 measured.** M3 calibrated and focused the instrument on its simulators, so it adds no device file and no figure to these:
- **The Alvium's own calibration,** its exposure and flat, with no white balance as it is monochrome, and its darks with the camera covered, is written three times, each run only when `TETERA_VIMBA_CAMERA` names the camera: P3.04's `camera_alvium.rs`, P3.06's `flat_alvium.rs`, and Checkpoint C's step 6, `web/e2e/checkpoint-c/alvium.spec.ts`. None has run: each waits for the owner's word, and what it finds goes in [allied-vision.md](allied-vision.md).
- **grblHAL's simulator** took the camera–stage mapping and the backlash in Checkpoint C's step 5, which measures no play there, as the simulator has none: where a real stage's backlash lies waits for the stage, as homing does. The backlash's first probe move had to be set to two of its 4 µm steps: at its 2 µm, the stage doesn't move for it, and the probe gives up ([P3.11's notes](../notes/P3.11.md#left)).
- **The simulators' own figures,** each calibration's time on both builds and pylon's emulator's live view on both builds against P2.19's, are [P3.11's baseline](../notes/P3.11.md#the-baseline): a simulator's timing, not a device's.

**Reading them.** Each figure is a simulator's unless the file says a device was attached. A simulator's timing isn't its device's, so each file lists what its simulator can't show, for the driver's phase to measure on the device.
