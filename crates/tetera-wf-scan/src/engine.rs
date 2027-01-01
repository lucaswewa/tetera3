//! A scan's run (ADR-0051), ported from microscope's `smart_scan` (P35, P36, P37, P51) and
//! Tetera's stop-and-go engine (its ADR-0022, P1.17a and P4.07b″):
//!
//! 1. **Before the first move:** the camera–stage mapping for the camera as it is set, or
//!    the scan is refused; for the histo scan, the background too, and the field where it
//!    begins holding a sample; the plan made from the mapping's view and the stage's travel,
//!    every site it knows checked against the travel.
//! 2. **Each site** the plan gives, until it ends: the stage moved there from below, still,
//!    and the site's work ([`site`](crate::site)); its frames written into the scan's
//!    dataset; a line of the log; the plan told.
//! 3. **The end,** however it comes: the stage back where the scan began, z too; the log and
//!    the record attached; the dataset finished, or abandoned for a cancel or a failure; and
//!    for a scan that finished with images, if asked, `stitch` run by its ID in the same
//!    job, given the scan.

use crate::cards::{self, STITCH};
use crate::log::ScanLog;
use crate::plan::{Planner, Site, Travel, View};
use crate::record::{Counts, Ending, ScanOutput, ScanRecord, Stitching, counted, took};
use crate::rig::{Rig, number, said};
use crate::settings::{AtEachSite, Judging, Scan};
use crate::site::{self, Judge, Work};
use crate::written::Written;
use serde_json::{Value, json};
use tetera_calibration::{background, mapping};
use tetera_ext_api::core::{Affine2, Error, ErrorKind, Id, Result, StagePos, Timestamp, Um};
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetSpec};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::Context;
use tetera_store::calibration::Calibrations;
use tetera_wf_autofocus::judge::Counts as Planes;

/// How a workflow makes its plan: from the camera's view, where the stage stands, and the
/// travel the sites are kept within.
pub type MakePlan<'p> = dyn Fn(&View, StagePos, &Travel) -> Result<Box<dyn Planner>> + 'p;

/// A scan workflow's run, as the engine takes it.
pub struct Spec<'s> {
    /// The workflow, by its ID.
    pub id: &'static str,
    /// What its scans are called, where their settings name none: `Snake scan`.
    pub title: &'static str,
    /// Its plan, for the log's first line: `a 3 × 2 snake`.
    pub described: String,
    /// The scan's own settings.
    pub scan: &'s Scan,
    /// How glass is told, for a workflow that tests every field: the histo scan's.
    pub judging: Option<Judging>,
    /// Its settings as they serialise, for the metadata and the record.
    pub settings: Value,
    /// Its plan, made from the camera's view, where the stage stands, and the travel.
    pub plan: &'s MakePlan<'s>,
}

/// Runs `order` on `ctx`'s instrument, the calibration sets named from `calibrations`.
pub fn run(ctx: &Context, calibrations: &Calibrations, order: &Spec) -> Result<JobResult> {
    ctx.check()?;
    let began = ctx.clock().stamp();
    let mut rig = Rig::new(ctx, order.scan.take_up_um)?;
    let setup = rig.setup()?;
    let mapping = mapping::current(&**ctx.settings(), &setup)?.ok_or_else(|| {
        Error::invalid_argument(format!(
            "there is no camera–stage mapping for {} as it is set now, so its fields can't be \
             found: map the camera to the stage first",
            setup.camera
        ))
    })?;
    let judge = match order.judging {
        Some(judging) => Some(judge(ctx, &setup, judging)?),
        None => None,
    };
    let start = rig.here()?.position;
    let view = View {
        width: setup.width,
        height: setup.height,
        image_to_stage: mapping.image_to_stage_matrix(),
    };
    let mut planner = (order.plan)(&view, start, &rig.travel()?)?;
    if let Some(judge) = &judge {
        let verdict = judge.test(&rig.frame()?)?;
        if !verdict.sample {
            return Err(Error::invalid_argument(format!(
                "the field where the scan begins is glass ({verdict}): move to the sample first"
            )));
        }
    }
    let calibration = (calibrations.current(&setup))
        .map(|current| json!({"set": current.set, "version": current.version.version}));
    let kept = match order.scan.at_each_site {
        AtEachSite::SmartStack => {
            Planes::new(order.scan.stack_window, order.scan.stack_planes).keep as u64
        }
        _ => 1,
    };
    let planned = planner.planned().map(|sites| sites.saturating_mul(kept));
    let mut spec = DatasetSpec::new(order.scan.name.clone(), DatasetKind::Scan);
    spec.planned = planned;
    spec.pixel_size = Some(Um(mapping.geometry().pixel_um));
    let [[a, b], [c, d]] = mapping.image_to_stage_matrix();
    spec.camera_to_stage = Some(Affine2::new(a, b, 0.0, c, d, 0.0));
    spec.metadata = json!({
        "settings": order.settings,
        "start": start,
        "calibration": calibration,
    });
    let mut log = ScanLog::new(ctx);
    log.info(format!(
        "Began {}: {}, {} at each site, from {}{}",
        order.title.to_lowercase(),
        order.described,
        order.scan.at_each_site.says(),
        said(&start),
        match planner.planned() {
            Some(n) => format!(", {} planned", counted(n, "site")),
            None => String::new(),
        }
    ));
    let work = Work {
        at_each_site: order.scan.at_each_site,
        stack: order.scan.stack(),
        judge: judge.as_ref(),
    };
    let mut scanning = Scanning {
        ctx,
        rig,
        log,
        written: Written::new(spec, order.title),
        counts: Counts::default(),
        planned,
        planned_sites: planner.planned(),
        z: start.z.um(),
    };
    let swept = scanning.sweep(&mut *planner, &work);
    scanning.end(order, &*planner, began, start, calibration, swept)
}

/// The background for the camera as `setup` has it, and the detection `judging` says:
/// refused without one.
fn judge(ctx: &Context, setup: &tetera_calibration::Setup, judging: Judging) -> Result<Judge> {
    let background = background::current(&**ctx.settings(), setup)?.ok_or_else(|| {
        Error::invalid_argument(format!(
            "there is no background for {} as it is set now, to tell glass from sample: \
             measure the background first",
            setup.camera
        ))
    })?;
    let detection = judging.detection(background.detection);
    detection.check(background.monochrome)?;
    Ok(Judge {
        background,
        detection,
    })
}

/// A scan as it runs.
struct Scanning<'c, 'a> {
    ctx: &'c Context<'a>,
    rig: Rig<'c, 'a>,
    log: ScanLog<'c, 'a>,
    written: Written<'a>,
    counts: Counts,
    /// The frames planned, where the plan knows its sites.
    planned: Option<u64>,
    /// The sites planned, where the plan knows them.
    planned_sites: Option<u64>,
    /// The z the next site begins at, µm, until the plan has one: where the last site left
    /// the stage, the focus where one was found.
    z: f64,
}

impl Scanning<'_, '_> {
    /// Each site `planner` gives, until it ends, with `work` done at each.
    fn sweep(&mut self, planner: &mut dyn Planner, work: &Work) -> Result<()> {
        while let Some(next) = planner.next() {
            self.ctx.check()?;
            let site = next.site;
            let z = next.z.map_or(self.z, |z| z.um());
            let to = StagePos {
                x: Um(site.at.x),
                y: Um(site.at.y),
                z: Um(z),
            };
            self.progress(&site, "moving");
            self.rig.go(to).map_err(|e| self.at(&site, e))?;
            self.progress(&site, "imaging");
            let (found, taken) = site::visit(self.ctx, &mut self.rig, work, &site, z)
                .map_err(|e| self.at(&site, e))?;
            let images = taken.len();
            for frame in taken {
                self.written
                    .write(self.ctx, frame)
                    .map_err(|e| self.at(&site, e))?;
                self.counts.images += 1;
            }
            self.counts.sites += 1;
            self.counts.glass += u64::from(found.glass());
            self.counts.failures += u64::from(found.failed());
            let line = format!("Site {}: {}", where_(&site), found.says(images));
            match found.failed() {
                true => self.log.warn(line),
                false => self.log.info(line),
            }
            let outcome = found.outcome(z);
            self.z = outcome.z.um();
            planner.visited(outcome);
        }
        Ok(())
    }

    /// `e`, which ended the scan at `site`, saying where.
    fn at(&self, site: &Site, e: Error) -> Error {
        e.context(format!("at site {}", where_(site)))
    }

    /// Says how far the scan has got, at `site`, `doing` what.
    fn progress(&self, site: &Site, doing: &str) {
        let of = match self.planned_sites {
            Some(n) => format!(" of {n}"),
            None => String::new(),
        };
        let message = format!(
            "Site {}{of}, at ({}, {}) µm: {} taken",
            u64::from(site.index) + 1,
            number(site.at.x),
            number(site.at.y),
            counted(self.counts.images, "image")
        );
        let progress = Progress::new(message)
            .in_phase(doing)
            .with_items(self.counts.images, self.planned);
        self.ctx.progress(progress);
    }

    /// The scan's end, `swept` as its sites were: the stage put back, the dataset finished
    /// or abandoned, then the stitch, if asked, for a scan that finished with images.
    fn end(
        mut self,
        order: &Spec,
        planner: &dyn Planner,
        began: Timestamp,
        start: StagePos,
        calibration: Option<Value>,
        swept: Result<()>,
    ) -> Result<JobResult> {
        self.ctx
            .progress(Progress::new("Taking the stage back").in_phase("returning"));
        match self.rig.put_back(start, swept.as_ref().err()) {
            Ok(_) => self.log.info(format!(
                "The stage is back where the scan began, {}",
                said(&start)
            )),
            Err(e) => self
                .log
                .warn(format!("The stage isn't back where the scan began: {e}")),
        }
        let ended = self.ctx.clock().stamp();
        let seconds = ended.mono.saturating_since(began.mono).as_secs_f64();
        let (ending, why) = match &swept {
            Ok(()) => (Ending::Finished, None),
            Err(e) if e.kind() == ErrorKind::Cancelled => (Ending::Cancelled, Some(e.to_string())),
            Err(e) => (Ending::Failed, Some(e.to_string())),
        };
        let taken = format!(
            "{} at {} in {}",
            counted(self.counts.images, "image"),
            counted(self.counts.sites, "site"),
            took(seconds)
        );
        match (&ending, &why, planner.ended()) {
            (Ending::Finished, _, Some(end)) => {
                self.log.info(format!("The plan ended: {}", end.says()));
                self.log.info(format!("The scan finished, taking {taken}"));
            }
            (Ending::Finished, _, None) => {
                self.log.info(format!("The scan finished, taking {taken}"))
            }
            (Ending::Cancelled, Some(why), _) => self
                .log
                .info(format!("The scan was cancelled: {why}; it took {taken}")),
            (_, Some(why), _) => self.log.warn(format!(
                "The scan {}: {why}; it took {taken}",
                ending_said(ending)
            )),
            _ => {}
        }
        let record = ScanRecord {
            workflow: order.id.to_owned(),
            settings: order.settings.clone(),
            start,
            calibration,
            began: began.utc,
            ended: ended.utc,
            sites: planner.sites().map(<[Site]>::to_vec),
            visits: planner.visits().to_vec(),
            plan_ended: planner.ended(),
            result: ending,
            why: why.clone(),
            counts: self.counts,
        };
        let text = self.log.text();
        let kept = match &why {
            None => self.written.end(&text, &record, None)?,
            Some(why) => {
                let abandoned = format!("{}: {why}", ending_said(ending));
                match self.written.end(&text, &record, Some(&abandoned)) {
                    Ok(kept) => kept,
                    Err(e) => {
                        self.ctx
                            .warn(format!("the scan's dataset couldn't be kept whole: {e}"));
                        None
                    }
                }
            }
        };
        if kept.is_none() && self.counts.images == 0 {
            self.ctx
                .info("The scan took no image, so it keeps no dataset");
        }
        if let Err(e) = swept {
            let said = match kept {
                Some(dataset) => format!(
                    "the scan took {taken}, kept incomplete as dataset {}",
                    dataset.id
                ),
                None => format!("the scan took {taken}"),
            };
            return Err(e.context(said));
        }
        let dataset = kept.map(|dataset| dataset.id);
        let stitching = match (order.scan.stitch_automatically, dataset) {
            (false, _) => Stitching::NotAsked,
            (true, None) => Stitching::NothingTaken,
            (true, Some(dataset)) => stitch(self.ctx, dataset)?,
        };
        let output = ScanOutput {
            dataset,
            images: self.counts.images,
            sites: self.counts.sites,
            glass: self.counts.glass,
            failures: self.counts.failures,
            seconds,
            ended: planner.ended(),
            stitching,
            downloads: cards::downloads(),
        };
        let value = serde_json::to_value(&output)
            .map_err(|e| Error::internal(format!("a scan's output: {e}")))?;
        Ok(JobResult::summary(output.summary()).with_output(value))
    }
}

/// `ending`, as the log says it: `finished`, `was cancelled`, `failed`.
fn ending_said(ending: Ending) -> &'static str {
    match ending {
        Ending::Finished => "finished",
        Ending::Cancelled => "was cancelled",
        Ending::Failed => "failed",
    }
}

/// Which `site` is, and where, as the log says it, counting from 1 as people do, where the
/// data counts from 0: `4 (column 2, row 2) at (1234.5, -67.8) µm`, or `4, "Well A1", at
/// …`.
fn where_(site: &Site) -> String {
    let at = format!("({}, {}) µm", number(site.at.x), number(site.at.y));
    let nth = u64::from(site.index) + 1;
    match (&site.name, site.column, site.row) {
        (Some(name), _, _) => format!("{nth}, {name:?}, at {at}"),
        (None, Some(column), Some(row)) => {
            let (column, row) = (u64::from(column) + 1, u64::from(row) + 1);
            format!("{nth} (column {column}, row {row}) at {at}")
        }
        _ => format!("{nth} at {at}"),
    }
}

/// `stitch` run by its ID within the scan's job, given `dataset`: what it did. Skipped,
/// and said, where no `stitch` is registered; said, and the scan kept, where it fails. A
/// cancel ends the run.
fn stitch(ctx: &Context, dataset: Id<Dataset>) -> Result<Stitching> {
    ctx.progress(Progress::new("Stitching the scan").in_phase("stitching"));
    let mut settings = Values::new();
    settings.insert("dataset".to_owned(), json!(dataset));
    match ctx.run(STITCH, settings) {
        Ok(result) => {
            let made = (result.output.get("dataset").cloned())
                .and_then(|made| serde_json::from_value(made).ok());
            ctx.info(format!("The scan was stitched: {}", result.summary));
            Ok(Stitching::Stitched {
                dataset: made,
                summary: result.summary,
            })
        }
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(e.context(format!(
            "the scan is kept, complete, as dataset {dataset}, unstitched"
        ))),
        Err(e) if e.kind() == ErrorKind::NotFound && e.message().starts_with("no workflow") => {
            ctx.info(format!(
                "The scan isn't stitched, as no `{STITCH}` workflow is registered: stitch it \
                 from its card once one is"
            ));
            Ok(Stitching::Skipped { why: e.to_string() })
        }
        Err(e) => {
            ctx.warn(format!(
                "The scan's stitching failed, and the scan is kept as it is: {e}"
            ));
            Ok(Stitching::Failed { why: e.to_string() })
        }
    }
}
