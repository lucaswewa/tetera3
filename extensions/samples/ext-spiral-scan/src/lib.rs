//! A sample extension: the workflow `spiral_scan`, which takes frames along a spiral from
//! where the stage is, into a scan's dataset, then goes back there; and the card the Gallery
//! shows its scans with. It is written against `tetera-ext-api` alone, as anyone's
//! extension would be (plan §4.2, ADR-0013), and the server installs it with its `samples`
//! feature on, as the extension `org.tetera.samples.spiral-scan` (ADR-0015).
//!
//! - [`spiral`]: the spiral's points, as far apart along it as its turns are;
//! - [`SpiralSettings`]: how many frames, how far apart, and the dataset's name;
//! - the workflow itself, whose run gives back a [`SpiralOutput`];
//! - [`card_type`]: how the Gallery shows a spiral scan.
//!
//! **A run** begins where the stage is, once it is still: the spiral's middle. It checks
//! every point of the spiral against the stage's travel before anything moves. Then, at
//! each point in turn, it moves the stage there, waits for it to settle, and takes a frame
//! through its context, as an extension can: the newest frame of the preview exposed from
//! then on while the camera streams, as it does for the server's live image, or a snap
//! while it doesn't. Each frame is recorded at its site of the scan, named for its point:
//! `point 1` is the middle. The dataset begins with the first frame, keeps the spiral as
//! its plan, and is finished once the last is written; then the stage goes back to the
//! middle.
//!
//! **A run cancelled, or failing,** part-way keeps what it took, marked incomplete. A move
//! cancelled, or taking too long, halts the stage where it is.
//!
//! Installed as the server installs it:
//!
//! ```
//! use tetera_ext_api::prelude::*;
//!
//! let mut registrar = Registrar::new();
//! let about = About::new("org.tetera.samples.spiral-scan", "Spiral scan", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, ext_spiral_scan::register))?;
//! let scan = &registrar.workflows().get(ext_spiral_scan::ID).unwrap();
//! assert_eq!(scan.item.descriptor().name, "Spiral scan");
//! assert_eq!(scan.by, "org.tetera.samples.spiral-scan");
//! assert!(registrar.card_types().get(ext_spiral_scan::CARD).is_some());
//! # Ok::<(), Error>(())
//! ```

mod card;
mod settings;
mod spiral;
mod workflow;

pub use card::card_type;
pub use settings::{LEAST_SPACING, MOST_FRAMES, MOST_SPACING, SpiralSettings, VERSION};
pub use spiral::spiral;
pub use workflow::{SLACK, SpiralOutput};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The workflow's ID, which names its Thing, its jobs' kind and its datasets' workflow.
pub const ID: &str = "spiral_scan";

/// The name of its card type, which shows the scans it made.
pub const CARD: &str = "samples.spiral_scan";

/// Registers the workflow `spiral_scan` and its card type, as the server installs them: as
/// the extension `org.tetera.samples.spiral-scan` (ADR-0015).
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(workflow::SpiralScan::new()?))?;
    r.card_type(card_type())
}

#[cfg(test)]
mod tests;
