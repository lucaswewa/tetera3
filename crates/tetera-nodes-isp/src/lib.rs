//! The ISP (plan §4.2, ADR-0039): the current calibration set's corrections in the live view,
//! in the order a camera's ISP has them, their nodes, each with its CPU step and its GPU twin,
//! and the workflows that measure them.
//!
//! | Module | What | Whose |
//! |---|---|---|
//! | [`dark`] | Master darks, the workflow `dark`, and the node that subtracts them | P3.06 |
//! | [`flat`] | A master flat, the workflow `flat`, and the node that divides it out | P3.06 |
//! | [`colour`] | White balance and a colour matrix, their workflows and nodes | P3.07 |
//! | [`denoise`] | A temporal mean and a bilateral filter, as the live view's nodes | P3.07 |
//!
//! The server makes an [`Isp`] over the calibration sets, `tetera-store`'s, and keeps it among
//! the host's services. It installs this crate as the extension [`EXTENSION`] with
//! [`register_with`], after the built-in extensions and before the packages, so that the
//! engine has its nodes (ADR-0015). Its recipe maker, and the `preview` Thing's with a node in
//! the live view (ADR-0034), build on [`Isp::preview`].
//!
//! A skeleton until P3.06 and P3.07 (docs/phases/m3.md): each module registers nothing yet,
//! and [`Isp::preview`] gives the recipe back as it came.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_acquire::Shape;
//! use tetera_ext_api::core::ManualClock;
//! use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
//! use tetera_ext_api::ui::MemorySettings;
//! use tetera_nodes_isp::Isp;
//! use tetera_nodes_stock::preview;
//!
//! let folder = std::env::temp_dir().join("tetera-isp-doc");
//! let settings = Arc::new(MemorySettings::new());
//! let sets = tetera_store::calibration::open(&folder, settings, Arc::new(ManualClock::default()))?;
//! let isp = Isp::new(sets);
//! let format = PixelFormat::Bayer16 { pattern: BayerPattern::Rggb, significant_bits: 12 };
//! let shape = Shape { format, region: (1920, 1440), bin: 2, size: (960, 720), quality: 80 };
//! let stock = preview::recipe(shape.format, shape.size, shape.bin, shape.quality)?;
//! // Until P3.06, nothing is corrected.
//! assert_eq!(isp.preview(stock.clone(), &shape)?, stock);
//! # Ok::<(), tetera_ext_api::core::Error>(())
//! ```

// Declared here by M3's kickoff, so that each phase owns only its own folder (plan §7.3).
pub mod colour;
pub mod dark;
pub mod denoise;
pub mod flat;

use std::sync::Arc;
use tetera_acquire::Shape;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_api::node::Recipe;
use tetera_store::calibration::Calibrations;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.nodes-isp";

/// The extension's name, for people.
pub const NAME: &str = "The ISP";

/// The ISP: the calibration sets its steps read, and how they go into the preview's recipe.
#[derive(Debug)]
pub struct Isp {
    calibrations: Arc<Calibrations>,
}

impl Isp {
    /// The ISP over `calibrations`, the instrument's calibration sets.
    pub fn new(calibrations: Arc<Calibrations>) -> Isp {
        Isp { calibrations }
    }

    /// The calibration sets its steps read.
    pub fn calibrations(&self) -> &Arc<Calibrations> {
        &self.calibrations
    }

    /// `recipe`, P1.14's preview recipe for a session's `shape`, with the ISP's steps put in,
    /// each module's in turn: dark, flat, then colour. Each step reads the current set as it
    /// runs, and gives a frame back as it came where nothing in the set fits it, so that the
    /// recipe plans and runs wherever P1.14's does: a failure with a node in the live view is
    /// the node's (ADR-0034).
    pub fn preview(&self, recipe: Recipe, shape: &Shape) -> Result<Recipe> {
        let recipe = dark::preview(self, recipe, shape)?;
        let recipe = flat::preview(self, recipe, shape)?;
        colour::preview(self, recipe, shape)
    }
}

/// What registers the ISP's nodes and workflows, reading `isp`'s calibration sets, as the
/// extension [`EXTENSION`]: for [`extension::from_fn`](tetera_ext_api::extension::from_fn),
/// before the engine takes the registrar's nodes.
pub fn register_with(isp: Arc<Isp>) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| {
        dark::register(r, &isp)?;
        flat::register(r, &isp)?;
        colour::register(r, &isp)?;
        denoise::register(r, &isp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::ManualClock;
    use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::ui::MemorySettings;
    use tetera_ext_api::version;
    use tetera_nodes_stock::preview;

    fn isp() -> Arc<Isp> {
        let folder = std::env::temp_dir().join("tetera-isp-unit");
        let settings = Arc::new(MemorySettings::new());
        let clock = Arc::new(ManualClock::default());
        let sets = tetera_store::calibration::open(&folder, settings, clock).unwrap();
        Arc::new(Isp::new(sets))
    }

    #[test]
    fn it_installs_as_an_extension_registering_nothing_yet() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, NAME, version::version());
        registrar
            .install(&extension::from_fn(about, register_with(isp())))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(registrar.nodes().is_empty());
        assert!(registrar.workflows().is_empty());
    }

    #[test]
    fn until_its_phases_the_preview_is_as_it_came_for_every_format() {
        let isp = isp();
        let formats = [
            PixelFormat::Bayer16 {
                pattern: BayerPattern::Grbg,
                significant_bits: 12,
            },
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Rggb,
            },
            PixelFormat::Mono8,
            PixelFormat::Mono16 {
                significant_bits: 12,
            },
            PixelFormat::Rgb8,
        ];
        for format in formats {
            let shape = Shape {
                format,
                region: (640, 480),
                bin: 1,
                size: (320, 240),
                quality: 60,
            };
            let stock = preview::recipe(format, shape.size, shape.bin, shape.quality).unwrap();
            assert_eq!(
                isp.preview(stock.clone(), &shape).unwrap(),
                stock,
                "{format:?}"
            );
        }
    }
}
