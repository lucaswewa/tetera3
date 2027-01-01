//! What a scan does at a site, once the stage is there and still (microscope's `acquire`,
//! P35, P36, P37 and P51):
//!
//! - **the background tested** first where the workflow asks, as the histo scan always does:
//!   a field of glass is passed by, nothing taken;
//! - **then the site's work:** a smart stack through P3.03's `smart_stack`, its kept planes
//!   each at its plane with its record as it was taken, with or without a focus found; or
//!   autofocus, run by its ID, then one capture, taken even where autofocus failed; or one
//!   capture where the stage is.
//!
//! A cancel, a stage stopped short, and any failure of the instrument's end the scan. A
//! smart stack refused before it moves, as one whose attempt would leave the z travel is,
//! fails the site alone: nothing is taken there, and the scan goes on.

use crate::plan::{Outcome, Site};
use crate::rig::{Rig, number};
use crate::settings::AtEachSite;
use tetera_calibration::background::{Background, Detection, Verdict};
use tetera_ext_api::core::{ErrorKind, Result, Um};
use tetera_ext_api::data::Place;
use tetera_ext_api::data::record::{Plane, Site as PlaceSite};
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::Context;
use tetera_wf_autofocus::AUTOFOCUS;
use tetera_wf_autofocus::judge::Counts;
use tetera_wf_autofocus::scope::{self, Scope, Taken};
use tetera_wf_autofocus::settings::SmartStackSettings;
use tetera_wf_autofocus::smart::{Climb, smart_stack};

/// How a field of glass is told from one of sample: the background, and the detection its
/// fields are tested by.
pub struct Judge {
    /// The background, P3.04's record for the camera as it is set.
    pub background: Background,
    /// The detection: the background's detector, at the scan's tolerance and coverage.
    pub detection: Detection,
}

impl Judge {
    /// Whether `frame`, the field where the stage is, holds a sample.
    pub fn test(&self, frame: &tetera_ext_api::core::Frame) -> Result<Verdict> {
        self.background.test(frame, &self.detection)
    }
}

/// What a site gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// Glass, passed by: the background's test, as it says itself.
    Glass {
        /// The test's verdict, said.
        verdict: String,
    },
    /// The focus, found at `z`, µm.
    InFocus {
        /// Where.
        z: f64,
    },
    /// No focus found: the planes about the sharpest kept, it at `z`, µm.
    Unfocused {
        /// Where the sharpest was.
        z: f64,
    },
    /// One capture, where the stage stood at `z`, µm, with no focusing asked.
    Captured {
        /// Where.
        z: f64,
    },
    /// Autofocus failed, for `why`; one capture where the stage stood, at `z`, µm.
    AutofocusFailed {
        /// Where the capture was taken.
        z: f64,
        /// Why autofocus failed.
        why: String,
    },
    /// The site's work failed, for `why`: nothing was taken there.
    Failed {
        /// Why.
        why: String,
    },
}

impl Found {
    /// What the plan is told: whether an image was taken, whether the focus was found, and
    /// the z the stage was left at, the focus where one was found, else `z`, where it stood.
    pub fn outcome(&self, z: f64) -> Outcome {
        match *self {
            Found::Glass { .. } | Found::Failed { .. } => Outcome::background(Um(z)),
            Found::InFocus { z } => Outcome::in_focus(Um(z)),
            Found::Unfocused { z } | Found::Captured { z } | Found::AutofocusFailed { z, .. } => {
                Outcome::unfocused(Um(z))
            }
        }
    }

    /// Whether it counts among the scan's failures: no focus found, autofocus failed, or
    /// the site's work failed.
    pub fn failed(&self) -> bool {
        matches!(
            self,
            Found::Unfocused { .. } | Found::AutofocusFailed { .. } | Found::Failed { .. }
        )
    }

    /// Whether it was glass.
    pub fn glass(&self) -> bool {
        matches!(self, Found::Glass { .. })
    }

    /// What it was, as the site's line in the log says it, with the `images` taken there.
    pub fn says(&self, images: usize) -> String {
        let taken = crate::record::counted(images as u64, "image");
        match self {
            Found::Glass { verdict } => format!("glass, passed by ({verdict})"),
            Found::InFocus { z } => format!("in focus at {} µm, {taken}", number(*z)),
            Found::Unfocused { z } => format!(
                "no focus found, {taken} kept about the sharpest, at {} µm",
                number(*z)
            ),
            Found::Captured { z } => format!("{taken} at {} µm", number(*z)),
            Found::AutofocusFailed { z, why } => format!(
                "autofocus failed ({why}), so {taken} where the stage stood, at {} µm",
                number(*z)
            ),
            Found::Failed { why } => format!("failed ({why}), no image"),
        }
    }
}

/// What is done at each site of a scan.
pub struct Work<'s> {
    /// What is done.
    pub at_each_site: AtEachSite,
    /// The smart stack's settings, where that is done.
    pub stack: SmartStackSettings,
    /// How glass is told, where the background is tested.
    pub judge: Option<&'s Judge>,
}

/// The place in the scan's dataset of a frame taken at `site`, at `plane` if it is one of
/// a stack's.
pub fn place(site: &Site, plane: Option<Plane>) -> Place {
    Place {
        site: Some(PlaceSite {
            index: site.index,
            column: site.column,
            row: site.row,
        }),
        plane,
        ..Place::default()
    }
}

/// What `work` gives at `site`, the stage there and still at `z`, µm: what was found, and
/// the frames taken, each recorded at its place, and named for a named site.
pub fn visit(
    ctx: &Context,
    rig: &mut Rig,
    work: &Work,
    site: &Site,
    z: f64,
) -> Result<(Found, Vec<Taken>)> {
    if let Some(judge) = work.judge {
        let frame = rig.frame()?;
        let verdict = judge.test(&frame)?;
        if !verdict.sample {
            let found = Found::Glass {
                verdict: verdict.to_string(),
            };
            return Ok((found, Vec::new()));
        }
    }
    let (found, mut taken) = match work.at_each_site {
        AtEachSite::SmartStack => stack(ctx, &work.stack, site)?,
        AtEachSite::Autofocus => autofocused(ctx, rig, site)?,
        AtEachSite::Capture => (Found::Captured { z }, vec![rig.take(place(site, None))?]),
    };
    for frame in &mut taken {
        frame.record.name = site.name.clone();
    }
    Ok((found, taken))
}

/// A smart stack from where the stage is, as `settings` say, its kept planes at `site`,
/// each at its plane, the lowest first: with or without a focus found, as a scan keeps
/// them. Refused before it moves, it fails the site alone.
fn stack(ctx: &Context, settings: &SmartStackSettings, site: &Site) -> Result<(Found, Vec<Taken>)> {
    let counts = Counts::new(settings.window, settings.planes);
    let mut scope = Scope::new(ctx, settings.measure)?;
    let climb = Climb {
        counts,
        step: settings.step_um,
        take_up: settings.take_up_um,
        travel: scope.travel(),
    };
    let smart = match smart_stack(&mut scope, climb, &mut refocus) {
        Ok(smart) => smart,
        Err(e) if e.kind() == ErrorKind::InvalidArgument => {
            return Ok((
                Found::Failed {
                    why: e.message().to_owned(),
                },
                Vec::new(),
            ));
        }
        Err(e) => return Err(e),
    };
    let Some(centre) = smart.kept.get(smart.centre).map(|shot| shot.z_um) else {
        let why = "the smart stack kept no plane".to_owned();
        return Ok((Found::Failed { why }, Vec::new()));
    };
    let found = match (smart.focused, smart.focus_um) {
        (true, Some(z)) if z.is_finite() => Found::InFocus { z },
        (true, _) => Found::InFocus { z: centre },
        (false, _) => Found::Unfocused { z: centre },
    };
    let taken = (smart.kept.into_iter().enumerate())
        .map(|(index, shot)| {
            let mut taken = shot.frame;
            let plane = Plane {
                index: index as u32,
                offset: Um(shot.z_um - centre),
            };
            taken.record.place = place(site, Some(plane));
            taken
        })
        .collect();
    Ok((found, taken))
}

/// Autofocus, as its settings are kept, from where the stage is: the focus it found,
/// where it left the stage, or None if it found none, the stage back where it started.
/// P3.03's `stacks.rs`'s, for a smart stack's attempts.
fn refocus(scope: &mut Scope) -> Result<Option<f64>> {
    match scope.ctx().run(AUTOFOCUS, Values::new()) {
        Ok(result) => Ok(result.output.get("z_um").and_then(|z| z.as_f64())),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            (scope.ctx()).info(format!("autofocus between attempts found no focus: {e}"));
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Autofocus by its ID, then one capture where it left the stage at `site`; where it
/// failed, the capture where the stage stands, and the failure said. A cancel, or a stage
/// stopped short, ends the scan.
fn autofocused(ctx: &Context, rig: &mut Rig, site: &Site) -> Result<(Found, Vec<Taken>)> {
    let focus = match ctx.run(AUTOFOCUS, Values::new()) {
        Err(e) if e.kind() == ErrorKind::Cancelled || scope::stopped_short(&e) => {
            return Err(e);
        }
        focus => focus,
    };
    let here = rig.here()?.position.z.um();
    let found = match focus {
        Ok(result) => match result.output.get("z_um").and_then(|z| z.as_f64()) {
            Some(z) if z.is_finite() => Found::InFocus { z },
            _ => Found::AutofocusFailed {
                z: here,
                why: "it gave no focus".to_owned(),
            },
        },
        Err(e) => Found::AutofocusFailed {
            z: here,
            why: e.to_string(),
        },
    };
    Ok((found, vec![rig.take(place(site, None))?]))
}
