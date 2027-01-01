//! The workflow `stitch` (P4.04, ADR-0052, docs/phases/m4.md): a scan stitched into a dataset
//! of its own, whose source is the scan, holding the mosaic's deep-zoom pyramid, an overview, a
//! thumbnail and the tables of tiles and pairs; and the card type that shows it in deep zoom.
//! A scan runs it by its ID once it ends, and its card's **Stitch** action runs it given the
//! dataset. Tetera's stitch workflow, and microscope's `stitch.rs`.
//!
//! - **Its settings** ([`StitchSettings`]): the scan, `dataset`, as a card's action gives it;
//!   whether each tile's place is refined by correlation, on by default, or left where the
//!   stage put it; and the stitched image's name, the scan's with ", stitched" after it by
//!   default. Given a stitched image it made, it stitches that image's scan again.
//! - **A run** reads the scan (P4.03's [`Scan`](crate::scan::Scan)), develops each tile
//!   through the calibration set the scan names, places the tiles, and draws the mosaic a band
//!   at a time into its pyramid ([`dzi`](crate::dzi)), the tiles developed again as the bands
//!   reach them. Placing takes the first 40 % of its progress, the pyramid the rest.
//! - **What it writes** is a [`Result`](tetera_ext_api::data::DatasetKind::Result) whose
//!   source is the scan, so that deleting the scan deletes it: the pyramid
//!   [`dzi::ARTIFACT`](crate::dzi::ARTIFACT) in parts ([`pyramid_artifact`]), the overview
//!   [`OVERVIEW`] and the thumbnail ([`attach_pictures`]), and the tables [`TILES`] and
//!   [`PAIRS`]. The kit's seed writes a stitched image of its own through the same.
//! - **Its result** says the mosaic's size, the pairs used, unsure and missed, and the time
//!   ([`Stitched`]).
//!
//! It holds no lock ([`LockUse::OptOut`](tetera_ext_api::job::LockUse)): it moves, lights and
//! captures nothing, so it runs beside a scan.

mod card;
mod pictures;
mod settings;
mod tables;
mod workflow;

pub use card::{CARD, card_type};
pub use pictures::{THUMBNAIL_QUALITY, attach_pictures, pyramid_artifact};
pub use settings::{SETTINGS_VERSION, StitchSettings, stitched_name};
pub use tables::{
    PAIRS_HEADER, PairRow, TILES_HEADER, TileRow, pair_rows, pairs_csv, tile_rows, tiles_csv,
};
pub use workflow::{Stitch, Stitched};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_store::calibration::Calibrations;

/// The workflow's ID, which its Thing is served by.
pub const ID: &str = "stitch";

/// The stitched image's overview: the mosaic at most
/// [`OVERVIEW_SIDE`](crate::dzi::OVERVIEW_SIDE) pixels on its longer side, as a JPEG.
pub const OVERVIEW: &str = "overview.jpg";

/// The table of tiles: where each lies in the mosaic, and how far from where the stage put
/// it ([`TileRow`]).
pub const TILES: &str = "tiles.csv";

/// The table of pairs: each pair of neighbours' shift, how sure it is, and what the places
/// found made of it ([`PairRow`]).
pub const PAIRS: &str = "pairs.csv";

/// Registers `stitch` and its card type, developing each tile through the set of
/// `calibrations` its scan names.
pub fn register(r: &mut Registrar, calibrations: &Arc<Calibrations>) -> Result<()> {
    r.workflow(Arc::new(Stitch::new(calibrations.clone())?))?;
    r.card_type(card_type())?;
    Ok(())
}
