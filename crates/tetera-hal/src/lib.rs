//! The hardware abstraction layer: one trait for each kind of device (camera, stage,
//! illumination, objective turret), with capabilities, configuration, events, fakes with
//! faults on demand, and the contract suites every implementation must pass.
//!
//! Two phases fill it at once, each in files of its own (`docs/phases/m0.md`):
//!
//! - **P0.08, the camera:** [`camera`], [`contract::camera`] and [`fake::camera`];
//! - **P0.08b, the stage, illumination and objective:** [`stage`], [`illumination`],
//!   [`objective`], and their modules in [`contract`] and [`fake`].
//!
//! What both use is here already: [`event::Events`], which hands a device's events to each
//! subscriber, and [`span::Span`], a range of values a setting takes. The crate root's
//! re-exports wait for P0.14, once both halves are in.

pub mod camera;
pub mod contract;
pub mod event;
pub mod fake;
pub mod illumination;
pub mod objective;
pub mod span;
pub mod stage;
