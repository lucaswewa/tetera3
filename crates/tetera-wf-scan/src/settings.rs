//! The scans' settings, version 1 (ADR-0051): each workflow's are its planner's (P4.01),
//! taken in whole, and the scan's own beside them. A workflow's settings refuse a name they
//! don't know, their own `deny_unknown_fields` doing it for the planner's (ADR-0048, 15).

use crate::plan::{GridSettings, HistoSettings, PositionsSettings};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_calibration::background::Detection;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::data::name::check_dataset_name;
use tetera_imaging::focus::Measure;
use tetera_wf_autofocus::settings::SmartStackSettings;

/// The settings' version, each workflow's.
pub const VERSION: u32 = 1;

/// What is done at each site a scan visits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AtEachSite {
    /// A smart stack through the focus, its planes about the sharpest kept, with or without
    /// a focus found: the default.
    #[default]
    SmartStack,
    /// Autofocus, as its settings are kept, then one capture where it left the stage.
    Autofocus,
    /// One capture where the stage is, at the z the plan gives.
    Capture,
}

impl AtEachSite {
    /// What it is, as the log says it: `a smart stack`, `autofocus and a capture`, `a
    /// capture`.
    pub fn says(self) -> &'static str {
        match self {
            Self::SmartStack => "a smart stack",
            Self::Autofocus => "autofocus and a capture",
            Self::Capture => "a capture",
        }
    }
}

/// What every scan's settings hold beside its plan's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Scan {
    /// What the scan's dataset is called in the Gallery: if this is empty, it is named by
    /// its workflow and when its first frame was taken, in UTC.
    #[schemars(length(max = 64))]
    pub name: String,
    /// What is done at each site.
    pub at_each_site: AtEachSite,
    /// How many planes a smart stack keeps, centred on the one in focus: odd, and no more
    /// than it judges together (P3.03's `planes`).
    #[schemars(range(min = 1, max = 9))]
    pub stack_planes: u32,
    /// How many of a smart stack's latest planes it judges together: odd, 3 to 9 (P3.03's
    /// `window`).
    #[schemars(range(min = 3, max = 9))]
    pub stack_window: u32,
    /// The step between a smart stack's planes, µm (P3.03's `step_um`).
    #[schemars(range(min = 0.05, max = 500.0))]
    pub stack_step_um: f64,
    /// The measure of a smart stack's sharpness (P3.03's `measure`).
    pub stack_measure: Measure,
    /// How far below each site the stage goes first, µm, on each axis it must: so that every
    /// site is reached moving up, its play taken up on the same side. A smart stack takes
    /// its planes up from as far below them.
    #[schemars(range(min = 0.0, max = 500.0))]
    pub take_up_um: f64,
    /// Whether the scan is stitched once it has finished, by the `stitch` workflow.
    pub stitch_automatically: bool,
}

impl Default for Scan {
    /// Named by its time; a smart stack at each site, on P3.03's defaults, the plane in focus
    /// alone, judged nine at a time, 2 µm apart, by the normalised variance; a take-up of
    /// 10 µm; stitched once it has finished.
    fn default() -> Self {
        let stack = SmartStackSettings::default();
        Self {
            name: String::new(),
            at_each_site: AtEachSite::default(),
            stack_planes: stack.planes,
            stack_window: stack.window,
            stack_step_um: stack.step_um,
            stack_measure: stack.measure,
            take_up_um: stack.take_up_um,
            stitch_automatically: true,
        }
    }
}

impl Scan {
    /// The smart stack its settings make, as P3.03's workflow would take it, keeping its
    /// planes with or without a focus, so that every site imaged has its images.
    pub fn stack(&self) -> SmartStackSettings {
        SmartStackSettings {
            planes: self.stack_planes,
            window: self.stack_window,
            step_um: self.stack_step_um,
            measure: self.stack_measure,
            save_on_failure: true,
            take_up_um: self.take_up_um,
            name: String::new(),
        }
    }

    /// What is wrong with them, each said: a name that can't be a dataset's, and the smart
    /// stack's settings, P3.03's limits, whatever is done at each site.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.name.is_empty()
            && let Err(e) = check_dataset_name(&self.name)
        {
            problems.push(format!("name: {}", e.message()));
        }
        problems.extend(self.stack().problems());
        problems
    }
}

/// How the histo scan tells a field of sample from one of glass: P3.04's tolerance and
/// coverage, by the detector the background was measured for.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Judging {
    /// How far from the background a cell's texture, or a pixel's colour, is sample: as a
    /// factor of the background's median cell's deviation, or in the background's
    /// deviations (P3.04's `tolerance`).
    #[schemars(range(min = 0.1, max = 100.0))]
    pub background_tolerance: f64,
    /// How much of a field, in percent, a sample must cover more of for the field to be
    /// imaged (P3.04's `coverage`).
    #[schemars(range(min = 0.0, max = 100.0))]
    pub sample_coverage: f64,
}

impl Default for Judging {
    /// P3.04's: a tolerance of 7, a sample covering more than 25 %.
    fn default() -> Self {
        let detection = Detection::default();
        Self {
            background_tolerance: detection.tolerance,
            sample_coverage: detection.coverage,
        }
    }
}

impl Judging {
    /// The detection a background measured with `detection` is tested by: its detector,
    /// with this tolerance and coverage.
    pub fn detection(&self, detection: Detection) -> Detection {
        Detection {
            tolerance: self.background_tolerance,
            coverage: self.sample_coverage,
            ..detection
        }
    }

    /// What is wrong with them, each said, as P3.04 says it.
    pub fn problems(&self) -> Vec<String> {
        (self.detection(Detection::default()).problems().into_iter())
            .map(|problem| format!("the background's {problem}"))
            .collect()
    }
}

/// A snake's settings, or a raster's: its grid's and the scan's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GridScan {
    /// The grid.
    #[serde(flatten)]
    pub plan: GridSettings,
    /// The scan's own.
    #[serde(flatten)]
    pub scan: Scan,
}

/// A list of places' settings: its places and the scan's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PositionsScan {
    /// The places.
    #[serde(flatten)]
    pub plan: PositionsSettings,
    /// The scan's own.
    #[serde(flatten)]
    pub scan: Scan,
}

/// The histo scan's settings: its spiral's, the scan's, and how a field of glass is told.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct HistoScan {
    /// The spiral.
    #[serde(flatten)]
    pub plan: HistoSettings,
    /// The scan's own.
    #[serde(flatten)]
    pub scan: Scan,
    /// How a field of glass is told.
    #[serde(flatten)]
    pub judging: Judging,
}

impl GridScan {
    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        refuse([self.plan.problems(), self.scan.problems()].concat())
    }
}

impl PositionsScan {
    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        refuse([self.plan.problems(), self.scan.problems()].concat())
    }
}

impl HistoScan {
    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        let problems = [
            self.plan.problems(),
            self.scan.problems(),
            self.judging.problems(),
        ];
        refuse(problems.concat())
    }
}

/// `problems` as one error, if there are any.
fn refuse(problems: Vec<String>) -> Result<()> {
    match problems.as_slice() {
        [] => Ok(()),
        problems => Err(Error::invalid_argument(problems.join("; "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tetera_ext_api::core::ErrorKind;
    use tetera_ext_api::ui::Settings;

    /// `T`'s settings as a workflow's are made, whose schema and default the workflow API
    /// checks (ADR-0011): its schema.
    fn schema_of<T: JsonSchema + Serialize + serde::de::DeserializeOwned + Default>() -> Value {
        let settings = Settings::typed::<T>(VERSION).unwrap();
        let versioned = serde_json::to_value(settings.schema()).unwrap();
        assert_eq!(versioned["version"], json!(VERSION), "{versioned:#}");
        versioned["schema"].clone()
    }

    #[test]
    fn the_defaults_run_and_are_openflexures_with_a_smart_stack_and_the_stitch() {
        GridScan::default().check().unwrap();
        HistoScan::default().check().unwrap();
        let scan = Scan::default();
        assert_eq!(scan.at_each_site, AtEachSite::SmartStack);
        assert!(scan.stitch_automatically);
        assert_eq!((scan.stack_planes, scan.stack_window), (1, 9));
        assert_eq!((scan.stack_step_um, scan.take_up_um), (2.0, 10.0));
        let histo = HistoScan::default();
        assert_eq!(histo.judging.background_tolerance, 7.0);
        assert_eq!(histo.judging.sample_coverage, 25.0);
        // A list has no places until it is given some.
        let said = PositionsScan::default().check().unwrap_err();
        assert!(said.message().contains("1 to 1000 places"), "{said}");
    }

    #[test]
    fn each_setting_reads_from_one_object_and_a_name_none_knows_is_refused() {
        let grid: GridScan = serde_json::from_value(json!({
            "columns": 4, "rows": 3, "overlap": 0.2, "at_each_site": "capture",
            "stack_planes": 3, "take_up_um": 5, "stitch_automatically": false, "name": "a",
        }))
        .unwrap();
        assert_eq!((grid.plan.columns, grid.plan.rows), (4, 3));
        assert_eq!(grid.scan.at_each_site, AtEachSite::Capture);
        assert_eq!((grid.scan.stack_planes, grid.scan.take_up_um), (3, 5.0));
        assert!(!grid.scan.stitch_automatically);
        let histo: HistoScan =
            serde_json::from_value(json!({"range_um": 800, "sample_coverage": 40})).unwrap();
        assert_eq!(histo.plan.range_um, 800.0);
        assert_eq!(histo.judging.sample_coverage, 40.0);
        assert_eq!(histo.judging.background_tolerance, 7.0);
        for unknown in [json!({"colums": 4}), json!({"stack_plane": 3})] {
            let said = serde_json::from_value::<GridScan>(unknown).unwrap_err();
            assert!(said.to_string().contains("unknown field"), "{said}");
        }
        // The histo scan's own aren't a grid's.
        assert!(serde_json::from_value::<GridScan>(json!({"sample_coverage": 40})).is_err());
    }

    #[test]
    fn what_cant_run_is_refused_saying_each_problem_at_once() {
        let grid = GridScan {
            plan: GridSettings {
                overlap: 0.9,
                ..GridSettings::default()
            },
            scan: Scan {
                name: " leading".into(),
                stack_window: 11,
                take_up_um: -1.0,
                ..Scan::default()
            },
        };
        let said = grid.check().unwrap_err();
        assert_eq!(said.kind(), ErrorKind::InvalidArgument);
        let said = said.message();
        for part in ["the overlap", "name: ", "3 to 9 planes", "the take-up"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        let histo = HistoScan {
            judging: Judging {
                background_tolerance: 0.0,
                sample_coverage: 101.0,
            },
            ..HistoScan::default()
        };
        let said = histo.check().unwrap_err().to_string();
        assert!(said.contains("the background's tolerance"), "{said}");
        assert!(said.contains("the background's coverage"), "{said}");
    }

    #[test]
    fn the_schemas_are_within_the_subset_each_setting_at_the_top() {
        let grid = schema_of::<GridScan>();
        assert_eq!(grid["additionalProperties"], json!(false), "{grid:#}");
        for name in [
            "columns",
            "rows",
            "overlap",
            "name",
            "at_each_site",
            "stack_planes",
            "stack_window",
            "stack_step_um",
            "stack_measure",
            "take_up_um",
            "stitch_automatically",
        ] {
            assert!(grid["properties"].get(name).is_some(), "{name}: {grid:#}");
        }
        let histo = schema_of::<HistoScan>();
        for name in [
            "range_um",
            "equal_steps",
            "background_tolerance",
            "sample_coverage",
        ] {
            assert!(histo["properties"].get(name).is_some(), "{name}: {histo:#}");
        }
        let positions = schema_of::<PositionsScan>();
        assert!(
            positions["properties"].get("places").is_some(),
            "{positions:#}"
        );
    }

    #[test]
    fn the_smart_stack_is_p3_03s_keeping_its_planes_without_a_focus() {
        let scan = Scan {
            stack_planes: 3,
            stack_window: 7,
            stack_step_um: 1.5,
            take_up_um: 4.0,
            ..Scan::default()
        };
        let stack = scan.stack();
        assert_eq!((stack.planes, stack.window), (3, 7));
        assert_eq!((stack.step_um, stack.take_up_um), (1.5, 4.0));
        assert!(stack.save_on_failure);
        stack.check().unwrap();
    }
}
