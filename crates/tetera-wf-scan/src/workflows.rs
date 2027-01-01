//! The four scan workflows, in `Category::Scan`, each a Thing by its ID (ADR-0014): a
//! snake and a raster over a grid, a list of places, and the histo scan, microscope's
//! `GridWorkflow` and `HistoWorkflow` (P35, P37) with Tetera's list. Each reads its
//! settings, its planner's and the scan's own, makes its plan, and runs the engine.

use crate::engine::{self, MakePlan, Spec};
use crate::plan::{self, Grid, Places, Planner, Spiral, Travel, View};
use crate::rig::number;
use crate::settings::{GridScan, HistoScan, PositionsScan, Scan, VERSION};
use crate::{HISTO, POSITIONS, RASTER, SNAKE};
use std::sync::Arc;
use tetera_ext_api::core::{Error, PointUm, Result, StagePos};
use tetera_ext_api::data::name::MAX_NAME;
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::panel::{
    Button, Element, Fold, Group, Help, Integer, Number, Select, Slider, TextField, Toggle,
};
use tetera_ext_api::ui::{Condition, Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};
use tetera_imaging::focus::Measure;
use tetera_store::calibration::Calibrations;

/// Which of the four a workflow is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A snake over a grid: each row the other way from the last.
    Snake,
    /// A raster over a grid: each row the same way.
    Raster,
    /// A list of places, in their order.
    Positions,
    /// The histo scan: a spiral over a tissue section, glass passed by.
    Histo,
}

impl Shape {
    /// All four, in the order they are registered.
    pub const ALL: [Shape; 4] = [Shape::Snake, Shape::Raster, Shape::Positions, Shape::Histo];

    /// Its workflow's ID.
    pub fn id(self) -> &'static str {
        match self {
            Shape::Snake => SNAKE,
            Shape::Raster => RASTER,
            Shape::Positions => POSITIONS,
            Shape::Histo => HISTO,
        }
    }

    /// What its scans are called: `Snake scan`.
    pub fn title(self) -> &'static str {
        match self {
            Shape::Snake => "Snake scan",
            Shape::Raster => "Raster scan",
            Shape::Positions => "Scan of places",
            Shape::Histo => "Histo scan",
        }
    }

    /// What the app says it does.
    fn blurb(self) -> &'static str {
        match self {
            Shape::Snake => {
                "Scans a grid of fields from where the stage is, each row the other way from \
                 the last, taking a smart stack at each field, and stitches it."
            }
            Shape::Raster => {
                "Scans a grid of fields from where the stage is, each row the same way, \
                 taking a smart stack at each field, and stitches it."
            }
            Shape::Positions => {
                "Visits a list of named places in their order, taking a smart stack at each, \
                 and stitches them."
            }
            Shape::Histo => {
                "Scans a tissue section from where the stage is, spiralling out over the \
                 sample and passing glass by, taking a smart stack at each field of sample, \
                 and stitches it."
            }
        }
    }
}

/// A scan workflow.
pub struct ScanWorkflow {
    shape: Shape,
    descriptor: WorkflowDescriptor,
    settings: Settings,
    calibrations: Arc<Calibrations>,
}

impl ScanWorkflow {
    /// The workflow of `shape`, naming its scans' calibration sets from `calibrations`.
    pub fn new(shape: Shape, calibrations: Arc<Calibrations>) -> Result<Self> {
        let settings = match shape {
            Shape::Snake | Shape::Raster => Settings::typed::<GridScan>(VERSION)?,
            Shape::Positions => Settings::typed::<PositionsScan>(VERSION)?,
            Shape::Histo => Settings::typed::<HistoScan>(VERSION)?,
        };
        let descriptor = WorkflowDescriptor::new(
            shape.id(),
            shape.title(),
            Category::Scan,
            settings.schema().clone(),
        )
        .blurb(shape.blurb())
        .panel(panel(shape));
        Ok(Self {
            shape,
            descriptor,
            settings,
            calibrations,
        })
    }

    /// Runs the engine for the scan `scan`, its settings `settings` as they serialise,
    /// `described` so, with `judging` where it tests every field, planned by `plan`.
    fn scan(
        &self,
        ctx: &Context,
        scan: &Scan,
        settings: &impl serde::Serialize,
        described: String,
        judging: Option<crate::settings::Judging>,
        plan: &MakePlan<'_>,
    ) -> Result<JobResult> {
        let settings = serde_json::to_value(settings)
            .map_err(|e| Error::internal(format!("a scan's settings: {e}")))?;
        let spec = Spec {
            id: self.shape.id(),
            title: self.shape.title(),
            described,
            scan,
            judging,
            settings,
            plan,
        };
        engine::run(ctx, &self.calibrations, &spec)
    }
}

impl Workflow for ScanWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        match self.shape {
            Shape::Snake | Shape::Raster => parse::<GridScan>(settings.clone())?.check(),
            Shape::Positions => parse::<PositionsScan>(settings.clone())?.check(),
            Shape::Histo => parse::<HistoScan>(settings.clone())?.check(),
        }
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let point = |start: StagePos| PointUm::new(start.x.um(), start.y.um());
        match self.shape {
            Shape::Snake | Shape::Raster => {
                let grid: GridScan = parse(settings)?;
                grid.check()?;
                let (order, way) = match self.shape {
                    Shape::Snake => (plan::Order::Snake, "snake"),
                    _ => (plan::Order::Raster, "raster"),
                };
                let described = format!("a {} × {} {way}", grid.plan.columns, grid.plan.rows);
                let plan = |view: &View, start: StagePos, travel: &Travel| {
                    let planner = Grid::new(order, &grid.plan, view, point(start), travel)?;
                    Ok(Box::new(planner) as Box<dyn Planner>)
                };
                self.scan(ctx, &grid.scan, &grid, described, None, &plan)
            }
            Shape::Positions => {
                let list: PositionsScan = parse(settings)?;
                list.check()?;
                let n = list.plan.places.len() as u64;
                let described = format!("a list of {}", crate::record::counted(n, "place"));
                let plan = |_: &View, start: StagePos, travel: &Travel| {
                    let places = Places::new(&list.plan, start, travel)?;
                    Ok(Box::new(places) as Box<dyn Planner>)
                };
                self.scan(ctx, &list.scan, &list, described, None, &plan)
            }
            Shape::Histo => {
                let histo: HistoScan = parse(settings)?;
                histo.check()?;
                let described = format!(
                    "a spiral within {} µm of its start",
                    number(histo.plan.range_um)
                );
                let plan = |view: &View, start: StagePos, travel: &Travel| {
                    let spiral = Spiral::new(&histo.plan, view, point(start), travel)?;
                    Ok(Box::new(spiral) as Box<dyn Planner>)
                };
                let judging = Some(histo.judging);
                self.scan(ctx, &histo.scan, &histo, described, judging, &plan)
            }
        }
    }
}

/// `shape`'s panel: its plan's settings, then the scan's, then a button to start it.
fn panel(shape: Shape) -> Panel {
    let mut elements: Vec<Element> = match shape {
        Shape::Snake | Shape::Raster => vec![
            Integer::new("columns", "Columns")
                .range(1, i64::from(plan::MOST_SITES))
                .into(),
            Integer::new("rows", "Rows")
                .range(1, i64::from(plan::MOST_SITES))
                .into(),
            overlap(),
        ],
        Shape::Positions => vec![
            Help::new(
                "The places are visited in their order, each by its name, at its x and y, and \
                 at its z where it has one.",
            )
            .into(),
        ],
        Shape::Histo => vec![
            overlap(),
            Number::new("range_um", "Range")
                .unit("µm")
                .range(100.0, 100_000.0)
                .step(100.0)
                .into(),
            Toggle::new("equal_steps", "Equal steps across and down").into(),
            Number::new("sample_coverage", "Sample covers more than")
                .unit("%")
                .range(0.0, 100.0)
                .step(1.0)
                .into(),
        ],
    };
    elements.extend(scan_panel(shape));
    elements.push(Button::new("run", "Start the scan").into());
    Panel::new(elements)
}

/// The overlap between neighbouring fields, a share of a field.
fn overlap() -> Element {
    Slider::new("overlap", "Overlap", 0.1, 0.7)
        .step(0.05)
        .into()
}

/// The scan's own settings, as every workflow's panel has them.
fn scan_panel(shape: Shape) -> Vec<Element> {
    let stacking = || Condition::equals("at_each_site", "smart_stack");
    let at_each_site = [
        ("A smart stack", "smart_stack"),
        ("Autofocus, then a capture", "autofocus"),
        ("A capture where the stage is", "capture"),
    ];
    let mut more = vec![
        Element::from(
            Integer::new("stack_window", "Planes judged")
                .range(3, 9)
                .step(2),
        )
        .when(stacking()),
        Element::from(Select::new("stack_measure", "Sharpness", measures())).when(stacking()),
        Number::new("take_up_um", "Take-up")
            .unit("µm")
            .range(0.0, 500.0)
            .step(1.0)
            .into(),
    ];
    if shape == Shape::Histo {
        more.push(
            Number::new("background_tolerance", "Background tolerance")
                .range(0.1, 100.0)
                .step(0.5)
                .into(),
        );
    }
    more.push(
        TextField::new("name", "Name")
            .max_length(MAX_NAME as u32)
            .into(),
    );
    vec![
        Select::new("at_each_site", "At each field", at_each_site).into(),
        Element::from(
            Integer::new("stack_planes", "Planes kept")
                .range(1, 9)
                .step(2),
        )
        .when(stacking()),
        Element::from(
            Number::new("stack_step_um", "Step")
                .unit("µm")
                .range(0.05, 500.0)
                .step(0.5),
        )
        .when(stacking()),
        Toggle::new("stitch_automatically", "Stitch automatically").into(),
        Group::section("More", more).fold(Fold::Closed).into(),
    ]
}

/// The sharpness measures, each with its label, as P3.03's panels offer them.
fn measures() -> [(&'static str, &'static str); 4] {
    let label = |m: Measure| match m {
        Measure::Brenner => "Brenner's gradient",
        Measure::LaplacianVariance => "Laplacian's variance",
        Measure::NormalisedVariance => "Normalised variance",
        Measure::Tenengrad => "Tenengrad",
    };
    Measure::ALL.map(|m| (label(m), m.name()))
}
