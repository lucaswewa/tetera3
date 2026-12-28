//! The steps after the exposure, each run by its ID within the calibration's job
//! (ADR-0043, 8 to 11).

use tetera_calibration::camera::{Skip, Step};
use tetera_ext_api::core::{Error, ErrorKind, Result};
use tetera_ext_api::job::Progress;
use tetera_ext_api::ui::Values;
use tetera_ext_api::workflow::Context;

/// Runs the workflow `id` within `ctx`'s run, with `settings` over those kept for it: the
/// step it ran, or skipped if no workflow `id` is registered. One that fails ends the
/// calibration, its error naming it; a cancel is given back as it came.
pub(crate) fn run(ctx: &Context, id: &str, settings: Values) -> Result<Step> {
    ctx.progress(Progress::new(format!("Running `{id}`")).in_phase(id));
    match ctx.run(id, settings) {
        Ok(result) => Ok(Step::ran(id, result.summary, result.output)),
        Err(e) if not_registered(&e, id) => {
            ctx.info(format!("`{id}` is skipped: {}", Skip::NotRegistered));
            Ok(Step::skipped(id, Skip::NotRegistered))
        }
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(e),
        Err(e) => Err(e.context(format!("`{id}` failed"))),
    }
}

/// Whether `e` is [`Context::run`]'s refusal of `id` before it runs, as no workflow `id` is
/// registered: by its kind and its words, which the frozen workflow API gives it. A step's
/// own `NotFound`, given back from its run, says something else (ADR-0043, 9).
pub(crate) fn not_registered(e: &Error, id: &str) -> bool {
    e.kind() == ErrorKind::NotFound
        && e.contexts().next().is_none()
        && e.message() == format!("no workflow `{id}` is registered")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_refusal_of_that_id_is_its_absence() {
        let refused = Error::not_found("no workflow `flat` is registered");
        assert!(not_registered(&refused, "flat"));
        assert!(!not_registered(&refused, "white_balance"), "another ID's");
        let inner = Error::not_found("no workflow `dark` is registered");
        assert!(
            !not_registered(&inner, "flat"),
            "a step's own run of another"
        );
        let own = Error::not_found("the instrument has no stage");
        assert!(!not_registered(&own, "flat"), "a step's own NotFound");
        let passed_on = Error::not_found("no workflow `flat` is registered").context("moving");
        assert!(
            !not_registered(&passed_on, "flat"),
            "given back through another"
        );
        let busy = Error::busy("no workflow `flat` is registered");
        assert!(!not_registered(&busy, "flat"), "another kind");
    }
}
