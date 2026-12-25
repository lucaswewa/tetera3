//! GenICam cameras, L2 (plan §4.3, P2.03, ADR-0025): one camera driver for every camera
//! whose vendor's SDK speaks GenICam, written once over a trait each SDK implements, so that
//! `tetera-pylon` and `tetera-vimba` write only their SDK's calls.
//!
//! A skeleton until P2.03 (docs/phases/m2.md): `GenicamSdk`, the calls a vendor's C API
//! gives; `GenicamCamera`, the HAL's `Camera` over any of them, with its watchdog and its
//! reconnecting; the loader both SDKs share; and a fake SDK with every fault on demand.
