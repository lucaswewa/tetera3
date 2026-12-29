//! The stage measured by the image (plan §4.2, P3.05, ADR-0044): the workflows
//! [`range_of_motion`](RANGE_OF_MOTION), [`recentre`](RECENTRE), [`backlash`](BACKLASH) and
//! [`z_direction`](Z_DIRECTION), each served as a Thing of its own, by its ID, and keeping
//! what they find in the record `calibration.stage`
//! ([`tetera_calibration::stage`], ADR-0039).
//!
//! - **`range_of_motion`** finds each end of x and y where the image stops following the
//!   stage, within the stage's travel and a bound about where it starts: a check step of
//!   [`CHECK_SHARE`] of the image's shorter side, sized by a probe move so that it needs no
//!   camera–stage mapping, and big steps of [`BIG_STEP`] checks. Where `autofocus` is
//!   registered (P3.03), it focuses at the start and at each end, and keeps how far the focus
//!   moved: the parasitic z.
//! - **`recentre`** moves x and y to the middle of the range, measuring it first where the
//!   record has none. The app then makes that the zero, through the `stage` Thing.
//! - **`backlash`** measures the motion lost turning back along x and y, with the stage's
//!   compensation off, for the app to set as `stage`'s `backlash_steps`.
//! - **`z_direction`** keeps which way the user saw the stage go along z for a move up, and
//!   what `stage`'s `axis_inverted.z` must be, for the app to set.
//!
//! None of them writes another owner's settings (ADR-0039, 10). Each moves the stage as the
//! `stage` Thing's frame counts (P1.17), takes its frames from the camera as it is set, and
//! registers them with P3.01's registration. A run that fails puts the stage back where it
//! started, unless it was cancelled, and keeps nothing.

mod backlash;
mod probe;
mod range;
mod recentre;
mod rig;
mod z_direction;

pub use backlash::{BACKLASH, BacklashSettings, FULL, MAX_TURN_MOVES, MOVE_SHARE};
pub use probe::{AGREE, PROBE_CONFIRMS, PROBE_DOUBLINGS, PROBE_SHARE, REACH_USE};
pub use range::{
    BIG_STEP, CHECK_SHARE, MAX_BIG_STEPS, MAX_SIDESTEPS, MAX_STEPS_BACK, MOVING_AGAIN,
    RANGE_OF_MOTION, RangeSettings, STILL_MOVING, TRUSTED_NEAR,
};
pub use recentre::{RECENTRE, RecentreSettings};
pub use z_direction::{SeenWay, Z_DIRECTION, ZDirectionSettings};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-stage";

/// The workflow the measurements focus with, by its ID, where it is registered (P3.03).
pub const AUTOFOCUS: &str = "autofocus";

/// Registers this crate's workflows, as the server installs it, as the extension
/// [`EXTENSION`]: `range_of_motion`, `recentre`, `backlash` and `z_direction`.
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(range::RangeOfMotion::new()?))?;
    r.workflow(Arc::new(recentre::Recentre::new()?))?;
    r.workflow(Arc::new(backlash::BacklashWorkflow::new()?))?;
    r.workflow(Arc::new(z_direction::ZDirectionWorkflow::new()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_its_four_workflows() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-stage", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert_eq!(
            registrar.workflows().ids(),
            [BACKLASH, RANGE_OF_MOTION, RECENTRE, Z_DIRECTION]
        );
        assert!(registrar.nodes().is_empty());
    }
}
