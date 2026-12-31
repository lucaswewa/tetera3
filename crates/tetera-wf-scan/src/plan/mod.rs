//! Where a scan goes (P4.01, ADR-0048, docs/phases/m4.md): the sites of a snake, a raster and
//! a list of places, and the histo scan's spiral, which grows around the sample as it finds
//! it. P4.01's notes open with the behaviour, OpenFlexure's, in this project's own words.
//!
//! - **A planner is pure:** no device, no store, no workflow and no clock. A scan asks it for
//!   the [`Next`] site, a stage position in µm in the stage's frame (P1.17) with a z to begin
//!   focusing from where it has one; tells it what the site gave, an [`Outcome`]; and stops
//!   once it has [ended](Planner::ended), saying why, an [`End`].
//! - **The step between fields,** a [`Step`], is the field of view less the overlap, through
//!   the camera–stage mapping's matrix, a [`View`]. Its grid runs right and down in the
//!   image, however the camera is turned or mirrored on its mount.
//! - **The planners:** a [`Grid`], snake or raster; [`Places`], a list of named places; and
//!   the [`Spiral`], the histo scan's. Each is made from its settings, [`GridSettings`],
//!   [`PositionsSettings`] and [`HistoSettings`], which the scan's workflows take as theirs.
//! - **Limits:** every site is within the stage's [`Travel`]. A grid's and a list's sites are
//!   all checked as the plan is made, before the first move; the spiral leaves out what is
//!   beyond it as it grows. A plan has at most [`MOST_SITES`].
//!
//! A snake on the defaults, through the simulator's camera at 10×, 0.24 µm a pixel:
//!
//! ```
//! use tetera_ext_api::core::{PointUm, Um};
//! use tetera_wf_scan::plan::{Bounds, End, Grid, GridSettings, Order, Outcome, Planner};
//! use tetera_wf_scan::plan::{Travel, View};
//!
//! # fn main() -> tetera_ext_api::core::Result<()> {
//! let view = View { width: 1_600, height: 1_200, image_to_stage: [[-0.24, 0.0], [0.0, -0.24]] };
//! let travel = Travel {
//!     x: Bounds::new(Um(-50_000.0), Um(50_000.0))?,
//!     y: Bounds::new(Um(-37_500.0), Um(37_500.0))?,
//!     z: Bounds::new(Um(-5_000.0), Um(5_000.0))?,
//! };
//! let settings = GridSettings::default();
//! let mut snake = Grid::new(Order::Snake, &settings, &view, PointUm::ORIGIN, &travel)?;
//! assert_eq!(snake.planned(), Some(6));
//! while let Some(next) = snake.next() {
//!     // Move to `next.site.at`, focus from `next.z` or from where the stage is, and image.
//!     snake.visited(Outcome::in_focus(next.z.unwrap_or(Um::ZERO)));
//! }
//! assert_eq!(snake.ended(), Some(End::AllVisited));
//! // 3 × 2, the fields 249.6 µm apart across and 187.2 µm down, the second row run back.
//! let last = &snake.visits()[5].site;
//! assert_eq!((last.column, last.row), (Some(0), Some(1)));
//! assert!((last.at.y - 187.2).abs() < 1e-9 && last.at.x.abs() < 1e-9);
//! # Ok(())
//! # }
//! ```

mod grid;
mod places;
mod settings;
mod spiral;
mod step;
mod travel;

pub use grid::{Grid, Order};
pub use places::Places;
pub use settings::{
    GridSettings, HistoSettings, LEAST_OVERLAP, LEAST_RANGE_UM, MOST_NAME, MOST_OVERLAP,
    MOST_PLACES, MOST_RANGE_UM, Place, PositionsSettings, VERSION,
};
pub use spiral::Spiral;
pub use step::{LEAST_STEP_UM, Step, View};
pub use travel::{Bounds, Travel};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use tetera_ext_api::core::{PointUm, Um};

/// The most sites a plan holds, or visits (Tetera's, P4.07a): a day's scan at a site a
/// second. A grid or a list with more is refused as it is made, before the first move; the
/// spiral, which finds its own, ends once it has visited this many, saying so.
pub const MOST_SITES: u32 = 100_000;

/// Where one of the spiral's sites is, in steps from its start: across the image and down
/// it. Its main sites are whole steps from the start; its between sites have a half in one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Steps {
    /// Steps across the image: right of the start where above zero.
    pub across: f64,
    /// Steps down the image: below the start where above zero.
    pub down: f64,
}

impl Steps {
    /// Whether it is halfway between two main sites: a between site.
    pub fn between(&self) -> bool {
        self.across.fract() != 0.0 || self.down.fract() != 0.0
    }
}

/// One site of a plan: where the stage goes, and which site it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Site {
    /// Its number, from 0, in the order the plan gives its sites, which is the order they are
    /// visited: the data API's `Site::index`.
    pub index: u32,
    /// Where the stage goes, µm, in the stage's frame (P1.17).
    pub at: PointUm,
    /// Its column, from 0, across the image: a grid's sites alone have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// Its row, from 0, down the image: a grid's sites alone have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    /// Its name, which the frames taken there are given: a list's sites alone have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where it is in steps from the start: the spiral's sites alone have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Steps>,
}

impl Site {
    /// The `index`th site, at `at`, with nothing else said of it.
    pub fn new(index: u32, at: PointUm) -> Self {
        Self {
            index,
            at,
            column: None,
            row: None,
            name: None,
            steps: None,
        }
    }

    /// Whether it is one of the spiral's between sites, halfway between two of its main ones.
    pub fn between(&self) -> bool {
        self.steps.is_some_and(|s| s.between())
    }
}

/// The site a plan gives next, and the z to begin focusing from there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Next {
    /// The site.
    pub site: Site,
    /// The z to begin focusing from, µm. None until the plan has one to go by: the scan then
    /// begins from where the stage is.
    pub z: Option<Um>,
}

/// What a site gave, as the scan tells its plan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outcome {
    /// Whether an image was taken there: not where the scan passed the site by as
    /// background.
    pub imaged: bool,
    /// Whether focusing found the focus there. A z that isn't a number counts as none found.
    pub focused: bool,
    /// The z where the stage was left, µm: the focus, where one was found.
    pub z: Um,
}

impl Outcome {
    /// Background: no image taken and no focus found, the stage left at `z`.
    pub fn background(z: Um) -> Self {
        Self {
            imaged: false,
            focused: false,
            z,
        }
    }

    /// An image taken, the focus found at `z`.
    pub fn in_focus(z: Um) -> Self {
        Self {
            imaged: true,
            focused: true,
            z,
        }
    }

    /// An image taken without the focus found, the stage left at `z`.
    pub fn unfocused(z: Um) -> Self {
        Self {
            imaged: true,
            focused: false,
            z,
        }
    }
}

/// A site visited, and what it gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Visit {
    /// The site.
    pub site: Site,
    /// Whether an image was taken there.
    pub imaged: bool,
    /// Whether focusing found the focus there, at a z that is a number.
    pub focused: bool,
    /// The z where the stage was left, µm.
    pub z: Um,
}

impl Visit {
    /// The visit to `site`, which gave `outcome`.
    fn of(site: Site, outcome: Outcome) -> Self {
        Self {
            site,
            imaged: outcome.imaged,
            focused: outcome.focused && outcome.z.0.is_finite(),
            z: outcome.z,
        }
    }
}

/// Why a plan ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// Every site it planned was visited: how a grid and a list end.
    AllVisited,
    /// The spiral reached its range: a site it would have grown to was further from its
    /// start.
    RangeReached,
    /// The spiral reached the stage's travel: a site it would have grown to was beyond it,
    /// and none was beyond its range.
    TravelReached,
    /// Background surrounds the sample: the spiral found no more of it.
    Surrounded,
    /// The spiral visited [`MOST_SITES`], the most a scan takes.
    MostSites,
}

impl End {
    /// What it says, for the scan's log.
    pub fn says(self) -> &'static str {
        match self {
            Self::AllVisited => "every site was visited",
            Self::RangeReached => "the spiral reached its range",
            Self::TravelReached => "the spiral reached the stage's travel",
            Self::Surrounded => "background surrounds the sample",
            Self::MostSites => "the spiral visited the most sites a scan takes, 100000",
        }
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.says())
    }
}

/// Plans a scan: asked for the next site, told what each gave, and ended, saying why.
pub trait Planner: Send + fmt::Debug {
    /// The site to visit next, and the z to begin focusing from there: none once it has
    /// ended.
    fn next(&self) -> Option<Next>;

    /// Tells it what the site [`next`](Self::next) gave was, so that it plans the next.
    /// Nothing, once it has ended.
    fn visited(&mut self, outcome: Outcome);

    /// The sites visited, in order, with what each gave.
    fn visits(&self) -> &[Visit];

    /// Why it ended: none while it has a site to give.
    fn ended(&self) -> Option<End>;

    /// Every site it gives, in order, where it knows them before the first: a grid's and a
    /// list's. None for the spiral, which finds its own as it goes.
    fn sites(&self) -> Option<&[Site]> {
        None
    }

    /// How many sites it has, where it knows them: the dataset's `planned`.
    fn planned(&self) -> Option<u64> {
        self.sites().map(|sites| sites.len() as u64)
    }
}

/// `v` as a message says it: to the nanometre, without trailing zeros.
fn said(v: f64) -> String {
    let rounded = (v * 1_000.0).round() / 1_000.0;
    // Adding zero says −0 as 0.
    format!("{}", rounded + 0.0)
}

/// `p` as a message says it: `(x, y) µm`.
fn said_at(p: PointUm) -> String {
    format!("({}, {}) µm", said(p.x), said(p.y))
}
