# Phase notes

One file per phase, `<id>.md`, in the shape [CLAUDE.md](../../CLAUDE.md) gives: what was built and how to try it, what was ported from where, deviations, what is left, and the gates' summary. The index is updated at each checkpoint.

| Phase | Notes |
|---|---|
| P0.01 | [The workspace, its rules and its gates](P0.01.md) |
| P0.02 | [Core types, the clock and frames](P0.02.md) |
| P0.03 | [The app's workspace and design system](P0.03.md) |
| P0.04 | Spike: the MIChrome 20 on Tucsen's Windows SDK. Waits for the camera to be attached |
| P0.05 | [Spike: pylon and Vimba X, on their simulated cameras](P0.05.md) |
| P0.06 | [Spike: grblHAL, on its simulator](P0.06.md). Its documentation read on 2026-12-21, and a session recorded on the simulator on 2026-12-27 |
| P0.07 | [The doctor](P0.07.md) |
| P0.08 | [The HAL: the camera](P0.08.md) |
| P0.08b | [The HAL: the stage, illumination and objective](P0.08b.md) |
| P0.09 | [Nodes, ports and recipes](P0.09.md) |
| P0.10 | [Datasets and the Gallery's model](P0.10.md) |
| P0.11 | [Server-described UI and settings](P0.11.md) |
| P0.12 | [Jobs and the instrument lock](P0.12.md) |
| P0.13 | [Workflows and the extension API](P0.13.md) |
| P0.14 | [The HAL against the spikes, and Checkpoint 0](P0.14.md) |
| P1.00 | [Kickoff: skeletons, entry points and the assembly](P1.00.md) |
| P1.01 | [The simulated stage](P1.01.md) |
| P1.02 | [Simulated specimens, on the CPU](P1.02.md) |
| P1.03 | [Compute backends: the CPU and CUDA](P1.03.md) |
| P1.04 | [Imaging algorithms](P1.04.md) |
| P1.05 | [JPEG encoding](P1.05.md) |
| P1.06 | [The job service](P1.06.md) |
| P1.07 | [The dataset store](P1.07.md) |
| P1.08 | [The pipeline engine](P1.08.md) |
| P1.09 | [API core: conventions, errors and generated Things](P1.09.md) |
| P1.10 | [The app's client](P1.10.md) |
| P1.11 | [The app's shell](P1.11.md) |
| P1.12 | [Server-described panels in the app](P1.12.md) |
| P1.13 | [The simulated camera, on the CPU](P1.13.md) |
| P1.14 | [Stock nodes, on the CPU and the GPU](P1.14.md) |
| P1.15 | [The frame bus, preview and the capture buffer](P1.15.md) |
| P1.16 | [The Rust client and the test kit](P1.16.md) |
| P1.17 | [Device Things](P1.17.md) |
| P1.18 | [System Things](P1.18.md) |
| P1.19 | [Gallery and dataset Things](P1.19.md) |
| P1.20 | [The View tab](P1.20.md) |
| P1.21 | [Logging, About and the status indicator](P1.21.md) |
| P1.22 | [The simulator on the GPU](P1.22.md) |
| P1.23 | [Media Things: streams and frames](P1.23.md) |
| P1.24 | [The capture workflow](P1.24.md) |
| P1.25 | [The simulation Thing](P1.25.md) |
| P1.26 | [The Control tab](P1.26.md) |
| P1.27 | [The Gallery tab](P1.27.md) |
| P1.28 | [The Settings tab](P1.28.md) |
| P1.29 | [Sample extensions](P1.29.md) |
| P1.30 | [Checkpoint A](P1.30.md) |
| P2.00 | [Kickoff: M2's specs, skeletons and entry points](P2.00.md) |
| P2.01 | Tucsen I: the SDK, sessions, opening and capabilities. Waits for the MIChrome 20, whose place the Alvium takes in M2 |
| P2.02 | Tucsen II: streaming, unplugging and the stall watchdog. Waits with P2.01 |
| P2.03 | [The GenICam camera core](P2.03.md) |
| P2.04 | [Basler cameras through pylon, on its emulator](P2.04.md) |
| P2.05 | [Allied Vision cameras through Vimba X, on its simulator](P2.05.md) |
| P2.06 | [grblHAL I: serial and TCP links, the protocol, status reports](P2.06.md) |
| P2.07 | [grblHAL II: moves, jogs, homing, halts, alarms and reconnecting, on grblHAL's simulator](P2.07.md) |
| P2.08 | [Shared memory on Windows](P2.08.md) |
| P2.09 | [Packages and installing them](P2.09.md) |
| P2.10 | [The Rust ABI and SDK: libraries loaded, and their nodes](P2.10.md) |
| P2.10b | [Frames and images across the ABI](P2.10b.md) |
| P2.11 | [The Python package: the worker's half and the authors' API](P2.11.md) |
| P2.11b | [The Python worker: processes, environments and nodes](P2.11b.md) |
| P2.12 | [Workflows, panels and card types from libraries](P2.12.md) |
| P2.12b | [Workflows and panels from Python](P2.12b.md) |
| P2.13 | [The developer kit and the guide](P2.13.md) |
| P2.14 | [The extensions Thing](P2.14.md) |
| P2.15 | [The Windows service](P2.15.md) |
| P2.16 | [Power and the host's health on Windows](P2.16.md) |
| P2.17 | [The app: extensions, a package uploaded, and the live view's node](P2.17.md) |
| P2.18 | [The app: Power, and the host's health](P2.18.md) |
| P2.19 | [Checkpoint B](P2.19.md) |
| P2.20 | grblHAL on the real stage. Replaced on 2026-12-27, by the owner's word: its checks run on grblHAL's simulator, in P2.07 |
| P2.21 | [The lab's network: where the server listens, and a token](P2.21.md) |
| P2.22 | [The app on the lab's network: the token, and the client's headers](P2.22.md) |
| P2.23 | [The extension API at 1.0](P2.23.md) |
| P2.24 | [A node in the live view](P2.24.md) |
| P2.25 | [Devices from libraries: a camera, a stage and a light across the ABI](P2.25.md) |
| P2.26 | [A real camera: Allied Vision's Alvium 1800 U-507m, on Vimba X](P2.26.md) |
| P2.27 | [The camera's contract, as a real camera keeps it](P2.27.md). Added on 2026-12-27, from P2.26's findings |
| P2.28 | [A way out of alarm for a stage that can't home](P2.28.md). Added on 2026-12-27, by the owner's word on P2.07's question |
| P3.00 | [Kickoff: M3's specs, skeletons and entry points](P3.00.md) |
| P3.01 | [Registration and sharpness](P3.01.md) |
| P3.02 | [The camera–stage mapping](P3.02.md) |
| P3.03 | [Autofocus, and basic and smart z-stacks](P3.03.md) |
| P3.04 | [Camera calibration and background detection](P3.04.md) |
| P3.05 | [The stage measured: range of motion, recentring, the z direction, backlash](P3.05.md) |
| P3.06 | [Darks, flats and calibration sets](P3.06.md) |
| P3.07 | [The ISP: white balance, colour matrix, denoising](P3.07.md) |
| P3.08 | [The simulator's calibration conditions: tilt, vignetting, dust, drift](P3.08.md) |
| P3.09 | [The calibration wizard](P3.09.md) |
| P3.10 | [Control: double-click to move, `a` and `c`](P3.10.md) |
| P3.11 | [Checkpoint C](P3.11.md) |
| P3.12 | [Settings: the calibrations](P3.12.md) |
| P3.13 | [The simulator's light](P3.13.md). Added after M3's first wave, as P3.09 and P3.12 needed a light to switch off for the darks |
| P3.14 | [The flat at three places](P3.14.md). Added after Checkpoint C, whose run by hand found a flat that kept a speck where two of the slide's overlapped |
| P3.15 | [The app's streams over each Thing's socket](P3.15.md). Added after Checkpoint C, whose run found two tabs on Control losing their connection |
| P4.00 | [Kickoff: M4's specs, skeletons and entry points](P4.00.md) |
| P4.01 | [Scan planners: snake, raster, positions, histo](P4.01.md) |
| P4.02 | [The scan engine, smart stacks and the scan log](P4.02.md) |
| P4.03 | [Stitching: placement, correlation, blending](P4.03.md) |
| P4.04 | [Deep-zoom pyramids and the `stitch` workflow](P4.04.md) |
| P4.05 | [The live stitching preview](P4.05.md) |
| P4.06 | [Sequences: timelapse](P4.06.md) |
| P4.07 | [The Slide Scan tab](P4.07.md) |
| P4.08 | [The Sequence tab](P4.08.md) |
| P4.09 | [The deep-zoom viewer](P4.09.md) |
| P4.10 | [Checkpoint D](P4.10.md) |
| P4.11 | [The data and workflow APIs at 1.1: artifacts in parts, and a category for processing](P4.11.md). Added at M4's kickoff, for the pyramid's parts, before P4.04 writes them |
| P4.12 | [What Checkpoint C left](P4.12.md). Added at M4's kickoff, for the paths no M4 phase owns |
