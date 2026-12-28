# The devices, measured

What each device and its SDK were measured to do on this laptop, one file for each, by M0's spikes. Each file says what its spike ran, when, and on what, and what its simulator can't show. The HAL's walk-throughs, [camera.md](../hal-walkthrough/camera.md) and [stage.md](../hal-walkthrough/stage.md), map the HAL to these files; the drivers in M2 start from them.

| File | Device | Measured on | Phase | State |
|---|---|---|---|---|
| [basler.md](basler.md) | Basler cameras, through pylon | pylon's camera emulator; no Basler camera attached | P0.05 | Measured, 2026-12-21 |
| [allied-vision.md](allied-vision.md) | Allied Vision cameras, through Vimba X | Vimba X's Camera Simulator; no Allied Vision camera attached | P0.05 | Measured, 2026-12-21 |
| `tucsen.md` | The Tucsen MIChrome 20, through TUCam | The camera | P0.04 | Waits for the camera to be attached (the owner's word, 2026-12-21). Until then, Tetera's `docs/hardware.md` at `407aeb6`, measured in WSL on the instrument PC, is what the HAL was checked against |
| `host.md` | The laptop: its USB controllers and sockets, GPU, disk and memory | The laptop | P0.04 | Waits with it |
| [grblhal.md](grblhal.md) | The stage's grblHAL controller | grblHAL's documentation so far; its simulator next | P0.06 | The documentation read, 2026-12-21, and the stage checked against it by P0.14; on `main` since 2026-12-25, without the simulator's run. That run is under way in P0.06's session, on the simulator the owner built, and its findings come after the contracts' freeze, under plan §7.5 |

**Reading them.** Each figure is a simulator's unless the file says a device was attached. A simulator's timing isn't its device's, so each file lists what its simulator can't show, for the driver's phase to measure on the device.
