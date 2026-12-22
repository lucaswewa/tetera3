//! The simulated stage (plan §4.3): a [`Stage`](tetera_hal::stage::Stage) whose moves run on
//! the clock, as trapezoids within each axis's speed and acceleration; with grblHAL's states
//! and alarms, homing, soft limits, backlash compensation, a scale in steps per µm and play in
//! its drive; with faults on demand; and where it truly is, beside where it reports.
//!
//! - [`VirtualStage`] is the stage, made from a [`VirtualStageConfig`]. Its own handle, which
//!   the simulation's controls reach through [`Stage::as_any`](tetera_hal::stage::Stage::as_any),
//!   has [`VirtualStage::inject`] for its faults and [`VirtualStage::truth`] for where it
//!   truly is.
//! - [`SimStages`] is the device provider `sim-stage` (ADR-0015), with its settings,
//!   [`SimStageSettings`], and their panel; [`register`] registers it.
//! - [`Profile`] is how a move goes in time, a trapezoid or a triangle.
//!
//! The decisions behind it are ADR-0016's, the simulator's.

pub mod config;
pub mod grbl;
pub mod motion;
mod plan;
pub mod provider;
pub mod stage;
mod timing;

pub use config::{VirtualAxis, VirtualStageConfig};
pub use grbl::{Alarm, GrblState};
pub use motion::{AxisLimits, Profile};
pub use provider::{KIND, SimStageSettings, SimStages};
pub use stage::{StageFault, StageTruth, VirtualStage};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.sim-stage` (ADR-0015): the device provider `sim-stage`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(SimStages::new()?))
}
