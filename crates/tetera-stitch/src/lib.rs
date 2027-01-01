//! Stitching (docs/phases/m4.md): a scan's tiles developed through the calibration set it was
//! taken under, placed where they truly are and blended into one picture; that picture written
//! as a deep-zoom pyramid by the workflow `stitch`; and a small mosaic drawn as a scan is
//! written, for the Slide Scan tab to show.
//!
//! | Part | What | Whose |
//! |---|---|---|
//! | The library: [`scan`], [`develop`], [`placement`], [`correlation`], [`solve`], [`mosaic`], [`synthetic`] | Each tile developed, expected by the stage, registered with its neighbours, solved and blended, a band of rows at a time | P4.03 |
//! | [`dzi`] | The mosaic as a DZI pyramid, each tile a part of one artifact | P4.04 |
//! | [`stitched`] | The workflow `stitch`: a scan's stitched image, a dataset of its own, and its card | P4.04 |
//! | [`live`] | Each scan being written, placed by the stage on a mosaic that grows | P4.05 |
//!
//! ## The library (ADR-0049)
//!
//! 1. **Read** a scan through `DatasetReader`'s methods ([`scan::Scan::read`]): one tile a
//!    site, the middle of a site's stack.
//! 2. **Develop** each tile ([`develop::Development`]) through the calibration set the scan
//!    names, in the ISP's order (ADR-0046), to 8-bit sRGB; as a capture's preview is, if it
//!    names none, saying so.
//! 3. **Expect** each where the stage puts it, back through the camera–stage mapping
//!    ([`placement::expected`]), and pair the neighbours along a side ([`placement::pairs`]).
//! 4. **Register** each pair ([`correlation::shift`]): P3.01's registration on the overlap, then
//!    once more on the overlap it found, and how sure that is.
//! 5. **Solve** every tile's place by weighted least squares ([`solve::solve`]), each group at
//!    the stage's mean place, a pair that misses by too much dropped, worst first.
//! 6. **Blend** ([`mosaic::Mosaic`]): each tile resampled to its place and feathered, the
//!    mosaic drawn a band of rows at a time, each tile developed as a band first needs it.
//!
//! [`placement::place`] does 3 to 5 for any tiles. [`synthetic`] makes tiles to try it on.
//!
//! [`register_with`] registers what [`stitched`] registers: P4.04's workflow `stitch` and its
//! card type. The server installs it as the extension [`EXTENSION`], given the calibration sets
//! (ADR-0015), so they are there with no change to the server.

pub mod correlation;
pub mod develop;
pub mod mosaic;
pub mod placement;
pub mod scan;
pub mod solve;
pub mod synthetic;

// Declared here by M4's kickoff, so that P4.04 and P4.05, side by side, each own only their
// own folders (plan §7.3).
pub mod dzi;
pub mod live;
pub mod stitched;

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_store::calibration::Calibrations;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.stitch";

/// What registers this crate's workflow and card type, as the extension [`EXTENSION`], for
/// [`extension::from_fn`](tetera_ext_api::extension::from_fn): what [`stitched`] registers,
/// P4.04's workflow `stitch`, which develops each tile through the set of `calibrations` its
/// scan names, and its card type.
pub fn register_with(
    calibrations: Arc<Calibrations>,
) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| stitched::register(r, &calibrations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Clock, ManualClock};
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::ui::MemorySettings;
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_at_most_stitch_and_no_node() {
        let folder = std::env::temp_dir().join("tetera-stitch-unit-install");
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let sets = tetera_store::calibration::open(&folder, Arc::new(MemorySettings::new()), clock);
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-stitch", version::version());
        let register = register_with(sets.unwrap());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        // P4.04's `stitch`, which may be there or not yet.
        let ids = registrar.workflows().ids();
        assert!(ids.iter().all(|id| *id == "stitch"), "{ids:?}");
        for (id, registered) in registrar.workflows().iter() {
            assert_eq!(registered.by, EXTENSION, "{id}");
        }
        assert!(registrar.nodes().is_empty());
    }
}
