//! The workflow `autofocus` (ADR-0042): the stage moved through z to where the camera's frames
//! are sharpest, by a sweep while the camera streams or by steps ([`search`]). It gives back
//! the z it found and the curve of sharpness against z ([`Focus`]), the job's output, which
//! P3.05's parasitic z reads as `z_um`.
//!
//! A run that finds no focus fails as [`ErrorKind::NotFound`](tetera_ext_api::core::ErrorKind),
//! saying why, the stage back where it started. One that fails otherwise, or is cancelled,
//! puts the stage back where it started too, from below, unless a move stopped short of its
//! target, as a halt stops one: then the stage is left where it stopped.

use crate::scope::Scope;
use crate::search::{Focus, Pass, Probe, search};
use crate::settings::{AutofocusSettings, MOST_RANGE_UM, MOST_TAKE_UP_UM, Mode, VERSION};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::job::JobResult;
use tetera_ext_api::ui::panel::{Button, Group, Input, Number, Select};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};
use tetera_imaging::focus::Measure;

/// The workflow's id: P3.05 and P3.10 run it by it, and the smart stack between attempts.
pub const ID: &str = "autofocus";

/// What it does, in a line.
const BLURB: &str = "Moves the stage through z to where the camera's frames are sharpest";

/// The workflow `autofocus`.
pub(crate) struct Autofocus {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Autofocus {
    /// `autofocus`, its settings at [`VERSION`].
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<AutofocusSettings>(VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Autofocus", Category::Focus, settings.schema().clone())
                .blurb(BLURB)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for Autofocus {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<AutofocusSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: AutofocusSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let mut scope = Scope::new(ctx, settings.measure)?;
        let focus = focused(&mut scope, &settings)?;
        let z = focus.found()?;
        let summary = format!(
            "In focus at {z:.2} µm, {:+.2} µm from where it started",
            z - focus.start_um
        );
        let output = serde_json::to_value(&focus)
            .map_err(|e| Error::internal(format!("autofocus's result as JSON: {e}")))?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The search from where `scope`'s stage is, as `settings` say: the stage put back where it
/// started if it fails, and what it found said to the log. No focus is a [`Focus`] without
/// one, the stage back at its start.
pub(crate) fn focused(scope: &mut Scope, settings: &AutofocusSettings) -> Result<Focus> {
    let start = scope.z()?;
    let travel = scope.travel();
    let found = search(scope, settings, travel);
    let ctx = scope.ctx();
    match &found {
        Ok(focus) => ctx.info(said(focus, settings)),
        Err(e) => {
            ctx.warn(format!("autofocus from {start:.2} µm failed: {e}"));
            scope.put_back(start, settings.take_up_um, e);
        }
    }
    found
}

/// What a search found, in a line for the log.
fn said(focus: &Focus, settings: &AutofocusSettings) -> String {
    let how = match focus.mode {
        Mode::Fast => "sweeping",
        Mode::Looping => "by steps",
    };
    let fallen = match (settings.mode, focus.mode) {
        (Mode::Fast, Mode::Looping) => ", as the camera doesn't stream",
        _ => "",
    };
    let (coarse, fine) = (focus.of(Pass::Coarse).len(), focus.of(Pass::Fine).len());
    let found = match (focus.z_um, &focus.why_not) {
        (Some(z), _) => format!("in focus at {z:.2} µm"),
        (None, why) => format!("no focus, {}", why.as_deref().unwrap_or("none found")),
    };
    format!(
        "autofocus {how}{fallen} from {:.2} µm by the {}: {coarse} coarse and {fine} fine \
         frames, rising {:.1} %; {found}{}{}",
        focus.start_um,
        settings.measure.name().replace('_', " "),
        focus.rise * 100.0,
        swept_again(focus),
        stepped(focus)
    )
}

/// What a fast search's passes saw of their frames, where one was swept again as too few
/// came, such as `; swept again as too few frames came: the coarse pass's sweeps saw 3, then
/// 29 of its 30`; else nothing.
fn swept_again(focus: &Focus) -> String {
    let said: Vec<String> = [(Pass::Coarse, "coarse"), (Pass::Fine, "fine")]
        .into_iter()
        .filter_map(|(pass, name)| {
            let sweeps: Vec<_> = focus.sweeps.iter().filter(|s| s.pass == pass).collect();
            let last = sweeps.last()?;
            let seen: Vec<String> = sweeps.iter().map(|s| s.seen.to_string()).collect();
            (sweeps.len() > 1).then(|| {
                format!(
                    "the {name} pass's sweeps saw {} of its {}",
                    seen.join(", then "),
                    last.planned
                )
            })
        })
        .collect();
    match said.is_empty() {
        true => String::new(),
        false => format!("; swept again as too few frames came: {}", said.join("; ")),
    }
}

/// What the last sweep of each pass of a fast search's that stepped saw of its frames, and how
/// long it took, such as `; stepped as the stage swept faster than asked: the fine pass's sweep
/// saw 2 of its 24 in 0.31 s, planned for 1.69 s`; else nothing.
fn stepped(focus: &Focus) -> String {
    let said: Vec<String> = [(Pass::Coarse, "coarse"), (Pass::Fine, "fine")]
        .into_iter()
        .filter(|(pass, _)| focus.stepped.contains(pass))
        .filter_map(|(pass, name)| {
            let sweeps: Vec<_> = focus.sweeps.iter().filter(|s| s.pass == pass).collect();
            let last = sweeps.last()?;
            let which = match sweeps.len() {
                1 => "sweep",
                _ => "last sweep",
            };
            Some(format!(
                "the {name} pass's {which} saw {} of its {} in {:.2} s, planned for {:.2} s",
                last.seen, last.planned, last.took_s, last.planned_s
            ))
        })
        .collect();
    match said.is_empty() {
        true => String::new(),
        false => format!(
            "; stepped as the stage swept faster than asked: {}",
            said.join("; ")
        ),
    }
}

/// The measures, as a panel offers them.
pub(crate) fn measures() -> [(&'static str, &'static str); 4] {
    let label = |m: Measure| match m {
        Measure::Brenner => "Brenner's gradient",
        Measure::LaplacianVariance => "Laplacian's variance",
        Measure::NormalisedVariance => "Normalised variance",
        Measure::Tenengrad => "Tenengrad",
    };
    Measure::ALL.map(|m| (label(m), m.name()))
}

/// Its panel: how it searches, how far and how finely, and a button to run it.
fn panel() -> Panel {
    let most = MOST_RANGE_UM;
    Panel::new(vec![
        Select::new("mode", "Search", [("Sweep", "fast"), ("Steps", "looping")])
            .help("A sweep while the camera streams is quicker; steps take a still frame at each")
            .into(),
        Number::new("range_um", "Range")
            .unit("µm")
            .range(0.1, most)
            .step(1.0)
            .help("How far it searches, centred on where the stage is")
            .into(),
        Group::section(
            "More",
            vec![
                Number::new("step_um", "Step")
                    .unit("µm")
                    .range(0.05, most)
                    .step(0.5)
                    .into(),
                Number::new("fine_range_um", "Fine range")
                    .unit("µm")
                    .range(0.05, most)
                    .step(1.0)
                    .into(),
                Number::new("fine_step_um", "Fine step")
                    .unit("µm")
                    .range(0.05, most)
                    .step(0.1)
                    .into(),
                Number::new("take_up_um", "Take-up")
                    .unit("µm")
                    .range(0.0, MOST_TAKE_UP_UM)
                    .step(1.0)
                    .help("How far below each position the stage goes first, past its play")
                    .into(),
                Select::new("measure", "Sharpness", measures()).into(),
            ],
        )
        .fold(tetera_ext_api::ui::panel::Fold::Closed)
        .into(),
        Button::new("run", "Autofocus").into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Sweep;

    /// A fast search's output, in focus at 1 µm, its passes swept as `sweeps` say, each sweep
    /// taking the 3 s it planned.
    fn found(sweeps: &[(Pass, usize, usize)]) -> Focus {
        Focus {
            z_um: Some(1.0),
            why_not: None,
            start_um: 0.0,
            mode: Mode::Fast,
            rise: 0.25,
            curve: Vec::new(),
            sweeps: (sweeps.iter())
                .map(|&(pass, planned, seen)| Sweep {
                    pass,
                    planned,
                    seen,
                    pace_s: 0.1,
                    planned_s: 3.0,
                    took_s: 3.0,
                })
                .collect(),
            stepped: Vec::new(),
        }
    }

    #[test]
    fn the_log_says_what_each_sweep_saw_where_a_pass_was_swept_again_or_stepped() {
        let settings = AutofocusSettings::default();
        let line = "autofocus sweeping from 0.00 µm by the normalised variance: 0 coarse and 0 fine \
                    frames, rising 25.0 %; in focus at 1.00 µm";
        let once = found(&[(Pass::Coarse, 30, 29), (Pass::Fine, 24, 24)]);
        assert_eq!(said(&once, &settings), line);
        let again = found(&[
            (Pass::Coarse, 30, 3),
            (Pass::Coarse, 30, 29),
            (Pass::Fine, 24, 11),
            (Pass::Fine, 24, 23),
        ]);
        assert_eq!(
            said(&again, &settings),
            format!(
                "{line}; swept again as too few frames came: the coarse pass's sweeps saw 3, \
                 then 29 of its 30; the fine pass's sweeps saw 11, then 23 of its 24"
            )
        );
        // The fine pass stepped, its sweep over in a tenth of the time it planned; and the
        // coarse too, after a second sweep.
        let mut fine = found(&[(Pass::Coarse, 30, 15), (Pass::Fine, 24, 2)]);
        fine.sweeps[1].took_s = 0.3;
        fine.stepped = vec![Pass::Fine];
        assert_eq!(
            said(&fine, &settings),
            format!(
                "{line}; stepped as the stage swept faster than asked: the fine pass's sweep saw \
                 2 of its 24 in 0.30 s, planned for 3.00 s"
            )
        );
        let mut both = found(&[
            (Pass::Coarse, 30, 9),
            (Pass::Coarse, 30, 4),
            (Pass::Fine, 24, 2),
        ]);
        both.sweeps[1].took_s = 1.0;
        both.sweeps[2].took_s = 0.3;
        both.stepped = vec![Pass::Coarse, Pass::Fine];
        assert_eq!(
            said(&both, &settings),
            format!(
                "{line}; swept again as too few frames came: the coarse pass's sweeps saw 9, \
                 then 4 of its 30; stepped as the stage swept faster than asked: the coarse \
                 pass's last sweep saw 4 of its 30 in 1.00 s, planned for 3.00 s; the fine \
                 pass's sweep saw 2 of its 24 in 0.30 s, planned for 3.00 s"
            )
        );
    }
}
