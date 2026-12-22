# Spikes

Throwaway probes that measure a device or an SDK before a driver is written, such as M0's `tucsen-probe`, `genicam-probe` and `grbl-probe`.

- Each is a crate of its own, **outside the workspace** (the root `Cargo.toml` excludes `spikes/`), with its own `Cargo.lock` and build folder, so its dependencies never reach the workspace's.
- What a spike finds goes into `docs/hardware/<device>.md`. The spike's code stays here, for the driver's phase to port from, and isn't maintained after.
- The workspace's gates don't build spikes. A spike keeps the workspace's rules where they apply: no device moves without the owner's word, and hardware runs only when its variable is set, such as `TETERA_TUCSEN=1`.
- Anything a spike's tool downloads or the owner supplies, such as grblHAL's simulator, stays out of git: the spike's own `.gitignore` says so.
