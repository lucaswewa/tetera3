//! `stitch`'s run: the scan read, its tiles placed, the mosaic drawn into its pyramid, and the
//! stitched image written, a dataset of its own.

use super::pictures::{attach_pictures, pyramid_artifact};
use super::settings::{SETTINGS_VERSION, StitchSettings, panel, stitched_name};
use super::tables::{pair_rows, pairs_csv, tile_rows, tiles_csv};
use super::{ID, PAIRS, TILES};
use crate::develop::Development;
use crate::dzi::{self, Pyramid};
use crate::mosaic::{Layout, Mosaic};
use crate::placement::{self, Frame};
use crate::scan::{Named, Scan};
use crate::solve::{Fate, Placed, Tie};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cell::Cell;
use std::sync::Arc;
use tetera_ext_api::core::{Error, ErrorKind, Id, Result};
use tetera_ext_api::data::{
    ArtifactKind, Dataset, DatasetKind, DatasetReader, DatasetSpec, DatasetWriter, NewArtifact,
    Store,
};
use tetera_ext_api::job::{JobResult, LockUse, Progress};
use tetera_ext_api::ui::{Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};
use tetera_store::calibration::Calibrations;

/// What the app says `stitch` does.
const BLURB: &str = "Stitches a scan's tiles into one picture, each placed where it truly lies \
                     and developed through the calibration set the scan was taken under, and \
                     writes it as a deep-zoom pyramid with an overview and tables of its tiles \
                     and pairs.";

/// How much of the progress placing the tiles takes; drawing the pyramid takes the rest
/// (Tetera's).
const PLACING: f64 = 0.4;

/// What a run of `stitch` gives back, and its stitched image's metadata keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stitched {
    /// The stitched image's dataset.
    pub dataset: Id<Dataset>,
    /// The scan it stitched.
    pub scan: Id<Dataset>,
    /// The mosaic's width and height, pixels.
    pub size: (u32, u32),
    /// Its pyramid's levels.
    pub levels: u32,
    /// The pyramid's tiles, of every level.
    pub pyramid_tiles: u64,
    /// The scan's tiles stitched: one a site.
    pub tiles: usize,
    /// Whether the tiles' places were refined by correlation, or are the stage's.
    pub correlation: bool,
    /// Pairs of neighbours whose shift the places found use.
    pub used: usize,
    /// Pairs left out as their shift was none, or not sure.
    pub unsure: usize,
    /// Pairs dropped as the places found missed their shift by too much.
    pub missed: usize,
    /// The calibration set and version its tiles were developed through, if any.
    pub calibration: Option<Named>,
    /// What developing its tiles left out, each said once.
    pub developed: Vec<String>,
    /// How long it took, s.
    pub seconds: f64,
}

/// The workflow `stitch`.
pub struct Stitch {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    calibrations: Arc<Calibrations>,
}

impl Stitch {
    /// `stitch`, developing each tile through the set of `calibrations` its scan names.
    pub fn new(calibrations: Arc<Calibrations>) -> Result<Self> {
        let settings = Settings::typed::<StitchSettings>(SETTINGS_VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Stitch", Category::Process, settings.schema().clone())
                .blurb(BLURB)
                .lock(LockUse::OptOut)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            calibrations,
        })
    }
}

impl Workflow for Stitch {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<StitchSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: StitchSettings = parse(settings)?;
        settings.check()?;
        let began = ctx.now();
        let asked = settings.dataset.ok_or_else(|| {
            Error::invalid_argument("dataset: none is given, so there is no scan to stitch")
        })?;
        let reader = scan_of(ctx.store().as_ref(), asked)?;
        let scan = Scan::read(reader.as_ref())?;
        let development = Development::of(scan.calibration, &self.calibrations);
        let frames = scan.frames()?;
        let count = frames.len();
        ctx.info(format!(
            "Stitching {count} tiles of {} ({})",
            reader.dataset().name,
            scan.dataset
        ));
        for said in development.said() {
            ctx.warn(said);
        }
        let tile = |k: usize| scan.develop(reader.as_ref(), &development, k);
        let placed = place(ctx, &frames, &tile, settings.correlation)?;
        ctx.check()?;
        let layout = Layout::of(&placed, (scan.shape.width, scan.shape.height))?;
        let geometry = dzi::Geometry::of(layout.size)?;
        let [used, unsure, missed] = fates(&placed.ties);
        let mut made = Stitched {
            dataset: Id::new(),
            scan: scan.dataset,
            size: layout.size,
            levels: geometry.levels(),
            pyramid_tiles: geometry.count(),
            tiles: count,
            correlation: settings.correlation,
            used,
            unsure,
            missed,
            calibration: development
                .version()
                .map(|(set, version)| Named { set, version }),
            developed: Vec::new(),
            seconds: 0.0,
        };
        let name = match &settings.name {
            Some(name) => name.clone(),
            None => stitched_name(&reader.dataset().name),
        };
        let mut spec = DatasetSpec::new(name, DatasetKind::Result);
        spec.pixel_size = reader.spec().pixel_size;
        spec.source = Some(scan.dataset);
        spec.workflow = Some(ID.to_owned());
        spec.metadata = json!({
            "settings": settings,
            "scan": scan.dataset,
            "size": layout.size,
            "levels": geometry.levels(),
            "tile_size": geometry.tile,
            "overlap": geometry.overlap,
            "quality": dzi::QUALITY,
            "correlation": settings.correlation,
            "pairs": { "used": used, "unsure": unsure, "missed": missed },
            "calibration": made.calibration,
        });
        let mut writer = ctx.begin(spec)?;
        made.dataset = writer.id();
        let mosaic = Mosaic::new(layout.clone(), tile);
        let written = write(
            ctx,
            writer.as_mut(),
            mosaic,
            &scan,
            &frames,
            &layout,
            &placed,
        );
        let pyramid = match written {
            Ok(pyramid) => pyramid,
            Err(e) => {
                let why = match e.kind() {
                    ErrorKind::Cancelled => "it was cancelled".to_owned(),
                    _ => e.to_string(),
                };
                let _ = writer.abandon(&why);
                return Err(e);
            }
        };
        writer.finish()?;
        made.developed = development.said();
        made.seconds = ctx.now().saturating_since(began).as_secs_f64();
        let summary = format!(
            "Stitched {count} tiles into {} × {} pixels, {} pyramid tiles: {used} pairs used, \
             {unsure} unsure, {missed} missed, in {:.1} s",
            made.size.0, made.size.1, pyramid.tiles, made.seconds
        );
        ctx.info(summary.clone());
        let output = serde_json::to_value(&made)
            .map_err(|e| Error::internal(format!("the result didn't serialise: {e}")))?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The scan of dataset `asked`, read from `store`: the dataset itself if it is a scan; its
/// source if it is a stitched image `stitch` made. Refused, as
/// [`ErrorKind::InvalidArgument`], for any other dataset.
fn scan_of(store: &dyn Store, asked: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
    let reader = store.read(asked)?;
    let dataset = reader.dataset();
    match dataset.kind {
        DatasetKind::Scan => Ok(reader),
        DatasetKind::Result if dataset.workflow.as_deref() == Some(ID) => {
            let source = reader.spec().source.ok_or_else(|| {
                Error::invalid_argument(format!(
                    "stitched image {asked} names no scan to stitch again"
                ))
            })?;
            let scan = store.read(source)?;
            if scan.dataset().kind != DatasetKind::Scan {
                return Err(Error::invalid_argument(format!(
                    "stitched image {asked} is of dataset {source}, a {}, not a scan",
                    scan.dataset().kind.name()
                )));
            }
            Ok(scan)
        }
        kind => Err(Error::invalid_argument(format!(
            "dataset {asked} is a {}, not a scan: `stitch` stitches a scan, or a stitched \
             image's scan again",
            kind.name()
        ))),
    }
}

/// Where each tile lies: refined by correlation, each tile asked of `tile` as the pairs need
/// it, told as the first [`PLACING`] of the progress; or where the stage put it.
fn place(
    ctx: &Context,
    frames: &[Frame],
    tile: &dyn Fn(usize) -> Result<tetera_imaging::Image<u8>>,
    correlation: bool,
) -> Result<Placed> {
    let count = frames.len();
    if !correlation {
        ctx.info("Each tile is placed where the stage put it, as correlation is off");
        return Ok(Placed {
            places: frames.iter().map(|f| f.expected).collect(),
            ties: Vec::new(),
        });
    }
    let told = |done: usize| {
        ctx.progress(
            Progress::new(format!("Placing {count} tiles"))
                .in_phase("placing")
                .with_items(done as u64, Some(count as u64))
                .with_fraction(PLACING * done as f64 / count.max(1) as f64),
        )
    };
    told(0);
    let asked = Cell::new(0usize);
    let placed = placement::place(
        frames,
        |k| {
            let image = tile(k)?;
            asked.set(asked.get() + 1);
            told(asked.get());
            Ok(image)
        },
        &placement::Options::default(),
        ctx.cancel(),
    )?;
    Ok(placed)
}

/// How many pairs were used, unsure and missed.
fn fates(ties: &[Tie]) -> [usize; 3] {
    let mut counts = [0; 3];
    for tie in ties {
        let k = match tie.fate {
            Fate::Used { .. } => 0,
            Fate::Unsure => 1,
            Fate::Missed { .. } => 2,
        };
        counts[k] += 1;
    }
    counts
}

/// Writes the stitched image into `writer`: `mosaic`'s pyramid in parts, told as the rest of
/// the progress; its overview and thumbnail; and the tables of `scan`'s tiles, expected at
/// `frames`, as `layout` and `placed` have them.
fn write<F>(
    ctx: &Context,
    writer: &mut dyn DatasetWriter,
    mut mosaic: Mosaic<F>,
    scan: &Scan,
    frames: &[Frame],
    layout: &Layout,
    placed: &Placed,
) -> Result<Pyramid>
where
    F: FnMut(usize) -> Result<tetera_imaging::Image<u8>>,
{
    let mut parts = writer.attach_parts(pyramid_artifact())?;
    let (_, height) = layout.size;
    let drawn = dzi::write(
        &mut mosaic,
        |name: &str, jpeg: &[u8]| parts.part(name, jpeg),
        ctx.cancel(),
        |done, _| {
            ctx.progress(
                Progress::new(format!("Drawing the mosaic: row {done} of {height}"))
                    .in_phase("drawing")
                    .with_fraction(PLACING + (1.0 - PLACING) * f64::from(done) / f64::from(height)),
            )
        },
    );
    let made = match drawn {
        Ok(made) => made,
        Err(e) => {
            let _ = parts.abandon();
            return Err(e);
        }
    };
    parts.finish(made.descriptor.as_bytes())?;
    ctx.check()?;
    attach_pictures(writer, &made, true)?;
    let tiles = NewArtifact {
        summary: "Where each tile lies in the mosaic, its top-left pixel, and how far that is \
                  from where the stage put it."
            .to_owned(),
        ..NewArtifact::new(TILES, ArtifactKind::Table, "text/csv")
    };
    let rows = tile_rows(scan, frames, layout);
    writer.attach(tiles, tiles_csv(&rows).as_bytes())?;
    let pairs = NewArtifact {
        summary: "Each pair of neighbouring tiles: the second's shift from the first, how sure \
                  it is, and what the places found made of it."
            .to_owned(),
        ..NewArtifact::new(PAIRS, ArtifactKind::Table, "text/csv")
    };
    writer.attach(pairs, pairs_csv(&pair_rows(&placed.ties)).as_bytes())?;
    Ok(made)
}
