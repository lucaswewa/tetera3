//! The hardware abstraction layer (ADR-0008): one trait for each kind of device, with its
//! capabilities, its configuration and its events; a fake of each, with faults on demand;
//! and the contract suites every implementation must pass.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, as a trigger, a reason for dropped frames or a device's event, and
//! keeps what it has. Each change is a phase of its own, run while no phase that uses it
//! is in progress: it bumps that version, and updates every implementation and caller with
//! it (plan §7.5).
//!
//! - [`Camera`], [`Stage`], [`Illumination`] and [`ObjectiveTurret`]: the traits, each in
//!   its module beside its types, [`camera`], [`stage`], [`illumination`] and [`objective`].
//! - [`fake`]: a fake of each kind, on the [`Clock`](tetera_core::Clock) it is given.
//! - [`contract`]: each kind's suite, `all(make, net)`, which the fakes, the simulators
//!   and the drivers pass.
//! - What every kind shares: a [`Problem`] with a setting, a [`Span`] of values, and
//!   [`Events`], which hands a device's events to each subscriber.
//!
//! The crate's root re-exports each module's main types, so `tetera_hal::Camera` names
//! what `tetera_hal::camera::Camera` does.

pub mod camera;
pub mod contract;
pub mod event;
pub mod fake;
pub mod illumination;
pub mod objective;
pub mod problem;
pub mod span;
pub mod stage;

pub use camera::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, CameraEvent, CameraMode,
    DropReason, Feature, FeatureKind, FrameSink, ModeField, ModeFormat, RoiSteps, Stamps, Stepped,
    Trigger, WhiteBalance, WhiteBalanceRange,
};
pub use event::Events;
pub use illumination::{
    Illumination, IlluminationCapabilities, IlluminationEvent, LightChannel, LightState,
    ManualIllumination,
};
pub use objective::{
    ManualTurret, Objective, ObjectiveTurret, TurretCapabilities, TurretEvent, TurretReading,
};
pub use problem::Problem;
pub use span::Span;
pub use stage::{
    Axis, AxisCapabilities, Backlash, Stage, StageCapabilities, StageEvent, StageReading,
    StageState, Velocity,
};
