# ADR-0002: Windows only, one machine, and the devices' stand-ins

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.01

## Context

Tetera ran in WSL2 on an instrument PC. WSL's clock stepped every 32 s, the camera needed USB/IP, the service couldn't start without a login, and from 2026-12-17 the camera's SDK measured a slower link and read out too slowly, for a reason never found ([lessons-learned.md](../lessons-learned.md)). The owner decided on 2026-12-21:

- Windows only, natively, with CUDA on the NVIDIA GPU; no WSL2 and no Linux build;
- one machine: the development laptop is also the instrument, and the MIChrome 20, and later the grblHAL stage, move to it (Q1);
- the stage isn't connected yet (Q2);
- Basler and Allied Vision cameras are used through their SDKs' simulated cameras (Q11).

## Decision

- **Target:** Windows 11, `x86_64-pc-windows-msvc`, as a Windows service. The toolchain is pinned in `rust-toolchain.toml` (1.100.0).
- **The machine:** this laptop (i7-12700H, 16 GB, RTX 3070 Ti Laptop 8 GB) builds, tests and runs the instrument. A phase that needs the MIChrome 20 connected is marked H in the plan's tables, and its measurements run with no other session building.
- **Stand-ins:** each device is first built and tested against a stand-in: recorded sessions for Tucsen's SDK, pylon's camera emulator for Basler, Vimba X's camera simulator for Allied Vision, and grblHAL's own simulator for the stage. Each real device is then checked when it is there: the MIChrome 20 in M2, the stage once connected (P2.20), real Basler and Allied Vision cameras once the owner has them.

## Consequences

- No platform layer for Linux: paths, services, shared memory and logging are Windows' own.
- Builds, tests and measurements share 16 GB of memory and 8 GB of GPU memory. GPU budgets are set for 8 GB (R13), and measurements wait for the builds (plan §7.4).
- The Basler and Allied Vision drivers are proven only on simulated cameras until a real one is checked (R10); the stage driver only on grblHAL's simulator, a proof of concept (R14), until the stage is connected.
