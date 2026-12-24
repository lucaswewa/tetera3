//! The spiral scan's settings, version 1, and the checks their schema can't make.

use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::data::name::check_dataset_name;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The most frames a run takes.
pub const MOST_FRAMES: u32 = 10_000;

/// The closest its turns may be, in µm.
pub const LEAST_SPACING: f64 = 0.1;

/// The farthest apart its turns may be, in µm.
pub const MOST_SPACING: f64 = 10_000.0;

/// How a run of `spiral_scan` lays out its spiral, and what it calls its dataset.
///
/// The spacing is the user's to give, in µm, as a workflow's context doesn't say how large
/// the camera's field is. Turns a little closer than the field's shorter side keep each
/// frame overlapping its neighbours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default, deny_unknown_fields)]
#[schemars(crate = "tetera_ext_api::schemars")]
pub struct SpiralSettings {
    /// How many frames it takes along the spiral, the first where the stage is.
    #[schemars(range(min = 1, max = 10000))]
    pub frames: u32,
    /// How far apart the spiral's turns are, and its frames along it, in µm. The first
    /// frames are a little closer, as the spiral curls most in its middle.
    #[schemars(range(min = 0.1, max = 10000.0), extend("unit" = "µm"))]
    pub spacing: f64,
    /// What the dataset is called in the Gallery: if this is empty, it is named by when its
    /// first frame was taken, in UTC.
    #[schemars(length(max = 64))]
    pub name: String,
}

impl Default for SpiralSettings {
    /// Ten frames, 250 µm apart, named by their time: on the simulator, whose field at 10×
    /// is 384 × 288 µm, each overlaps its neighbours.
    fn default() -> Self {
        Self {
            frames: 10,
            spacing: 250.0,
            name: String::new(),
        }
    }
}

impl SpiralSettings {
    /// Every problem the schema can't see, each as `<setting>: <why>`: a count of frames or
    /// a spacing out of range, and a name that can't be a dataset's. Whether the spiral
    /// fits the stage's travel is the run's to find out, from where the stage is.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !(1..=MOST_FRAMES).contains(&self.frames) {
            out.push(format!("frames: 1 to {MOST_FRAMES}, not {}", self.frames));
        }
        if !(LEAST_SPACING..=MOST_SPACING).contains(&self.spacing) {
            out.push(format!(
                "spacing: {LEAST_SPACING} to {MOST_SPACING} µm, not {}",
                self.spacing
            ));
        }
        if !self.name.is_empty()
            && let Err(e) = check_dataset_name(&self.name)
        {
            out.push(format!("name: {}", e.message()));
        }
        out
    }

    /// Refuses them, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind)
    /// naming every problem joined by `; `, if they have any.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(problems.join("; ")))
    }
}
