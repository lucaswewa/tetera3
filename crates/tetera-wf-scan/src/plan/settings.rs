//! The planners' settings, each at [`VERSION`], with OpenFlexure's defaults and their limits,
//! and the problems each refuses before a plan is made. The scan's workflows take them as
//! theirs (P4.02), beside their own.
//!
//! Each refuses a name it doesn't know, as P3.03's do. A workflow's settings can still take
//! them in whole with `#[serde(flatten)]`: serde gives a flattened struct only its own names,
//! and schemars leaves its refusal out of the workflow's schema, so the workflow's own
//! `#[serde(deny_unknown_fields)]` refuses what neither knows.

use super::MOST_SITES;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use tetera_ext_api::core::{Error, Result};

/// The settings' version, each planner's.
pub const VERSION: u32 = 1;

/// The least overlap between neighbouring fields, a share of a field: OpenFlexure's.
pub const LEAST_OVERLAP: f64 = 0.1;

/// The most overlap between neighbouring fields: OpenFlexure's.
pub const MOST_OVERLAP: f64 = 0.7;

/// The least range of the spiral, µm.
pub const LEAST_RANGE_UM: f64 = 100.0;

/// The most range of the spiral, µm: 10 cm, more than a slide's length.
pub const MOST_RANGE_UM: f64 = 100_000.0;

/// The most places in a list (Tetera's).
pub const MOST_PLACES: usize = 1_000;

/// The longest name of a place, in characters: the data API's longest name, as the frames
/// taken there are given it.
pub const MOST_NAME: usize = 64;

/// The most of a list's places' problems said, before the rest are counted.
const MOST_SAID: usize = 10;

/// A snake's or a raster's settings: the grid's columns and rows, from where the stage is as
/// its first corner, and how much neighbouring fields overlap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GridSettings {
    /// How many columns, across the image.
    #[schemars(range(min = 1, max = 100000))]
    pub columns: u32,
    /// How many rows, down the image.
    #[schemars(range(min = 1, max = 100000))]
    pub rows: u32,
    /// How much of each field its neighbours overlap, a share of its width across and of its
    /// height down.
    #[schemars(range(min = 0.1, max = 0.7))]
    pub overlap: f64,
}

impl Default for GridSettings {
    /// OpenFlexure's: 3 columns by 2 rows, overlapping by 0.35.
    fn default() -> Self {
        Self {
            columns: 3,
            rows: 2,
            overlap: 0.35,
        }
    }
}

impl GridSettings {
    /// What is wrong with them, each said: none if a plan can be made of them.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, n) in [("columns", self.columns), ("rows", self.rows)] {
            if !(1..=MOST_SITES).contains(&n) {
                problems.push(format!("the {name} are 1 to {MOST_SITES}, not {n}"));
            }
        }
        let sites = u64::from(self.columns) * u64::from(self.rows);
        if sites > u64::from(MOST_SITES) {
            problems.push(format!(
                "a grid of {} by {} is {sites} sites; a scan takes at most {MOST_SITES}",
                self.columns, self.rows
            ));
        }
        overlap(&mut problems, self.overlap);
        problems
    }

    /// [`problems`](Self::problems) as an [`ErrorKind::InvalidArgument`] error, if there are
    /// any.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// The histo scan's settings: how much neighbouring fields overlap, how far from its start
/// the spiral may grow, and whether its steps across and down are made equal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct HistoSettings {
    /// How much of each field its neighbours overlap, a share of its width across and of its
    /// height down.
    #[schemars(range(min = 0.1, max = 0.7))]
    pub overlap: f64,
    /// How far from where it starts the spiral may grow, µm, in a straight line.
    #[schemars(range(min = 100.0, max = 100000.0))]
    pub range_um: f64,
    /// Whether the steps across and down are both made the shorter's length.
    pub equal_steps: bool,
}

impl Default for HistoSettings {
    /// OpenFlexure's overlap, 0.35, and its steps as the fields are, not made equal; and a
    /// range of 5 mm, a section's reach on a slide, as OpenFlexure's range is in its motors'
    /// steps.
    fn default() -> Self {
        Self {
            overlap: 0.35,
            range_um: 5_000.0,
            equal_steps: false,
        }
    }
}

impl HistoSettings {
    /// What is wrong with them, each said: none if a plan can be made of them.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        overlap(&mut problems, self.overlap);
        let range = self.range_um;
        if !(range.is_finite() && (LEAST_RANGE_UM..=MOST_RANGE_UM).contains(&range)) {
            problems.push(format!(
                "the range is {LEAST_RANGE_UM} to {MOST_RANGE_UM} µm, not {range}"
            ));
        }
        problems
    }

    /// [`problems`](Self::problems) as an [`ErrorKind::InvalidArgument`] error, if there are
    /// any.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// A named place to visit, in the stage's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// Its name, which the frames taken there are given: 1 to 64 characters, no control
    /// characters, beginning and ending with neither a space, and no other place's.
    #[schemars(length(min = 1, max = 64))]
    pub name: String,
    /// Its x, µm.
    pub x_um: f64,
    /// Its y, µm.
    pub y_um: f64,
    /// Its z to begin focusing from, µm. Without one, the last focus found is begun from, or
    /// else the z where the scan began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_um: Option<f64>,
}

impl Place {
    /// The place `name` at (`x_um`, `y_um`), without a z of its own.
    pub fn new(name: impl Into<String>, x_um: f64, y_um: f64) -> Self {
        Self {
            name: name.into(),
            x_um,
            y_um,
            z_um: None,
        }
    }

    /// The same place, with `z_um` its own.
    pub fn at_z(self, z_um: f64) -> Self {
        Self {
            z_um: Some(z_um),
            ..self
        }
    }

    /// What is wrong with it, alone.
    fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let name = &self.name;
        let length = name.chars().count();
        let fine = (1..=MOST_NAME).contains(&length)
            && !name.starts_with(' ')
            && !name.ends_with(' ')
            && !name.chars().any(char::is_control);
        if !fine {
            problems.push(format!(
                "a place's name, {name:?}: 1 to {MOST_NAME} characters, no control characters, \
                 beginning and ending with neither a space"
            ));
        }
        let z = self.z_um.unwrap_or(0.0);
        if ![self.x_um, self.y_um, z].iter().all(|v| v.is_finite()) {
            problems.push(format!(
                "place {name:?}, at ({}, {}, {:?}) µm: its coordinates are numbers",
                self.x_um, self.y_um, self.z_um
            ));
        }
        problems
    }
}

/// A list of places' settings: the places, in the order they are visited.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PositionsSettings {
    /// The places, in the order they are visited: 1 to 1,000, each named.
    #[schemars(length(max = 1000))]
    pub places: Vec<Place>,
}

impl PositionsSettings {
    /// What is wrong with them, each said: none if a plan can be made of them. None by
    /// default, an empty list, is one.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let n = self.places.len();
        if !(1..=MOST_PLACES).contains(&n) {
            problems.push(format!("a list has 1 to {MOST_PLACES} places, not {n}"));
        }
        let mut places = Vec::new();
        let mut names = BTreeSet::new();
        let mut twice = BTreeSet::new();
        for place in &self.places {
            places.extend(place.problems());
            if !names.insert(place.name.as_str()) {
                twice.insert(place.name.as_str());
            }
        }
        places.extend((twice.iter()).map(|name| format!("more than one place is named {name:?}")));
        let more = places.len().saturating_sub(MOST_SAID);
        problems.extend(places.into_iter().take(MOST_SAID));
        if more > 0 {
            problems.push(format!("and {more} more of the places' problems"));
        }
        problems
    }

    /// [`problems`](Self::problems) as an [`ErrorKind::InvalidArgument`] error, if there are
    /// any.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
    pub fn check(&self) -> Result<()> {
        refuse(self.problems())
    }
}

/// The overlap's problem, if it has one.
fn overlap(problems: &mut Vec<String>, overlap: f64) {
    if !(overlap.is_finite() && (LEAST_OVERLAP..=MOST_OVERLAP).contains(&overlap)) {
        problems.push(format!(
            "the overlap is {LEAST_OVERLAP} to {MOST_OVERLAP}, not {overlap}"
        ));
    }
}

/// `problems`, joined, as an [`ErrorKind::InvalidArgument`] error, if there are any.
///
/// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
fn refuse(problems: Vec<String>) -> Result<()> {
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::invalid_argument(problems.join("; ")))
}
