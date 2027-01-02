//! Autofocus, and basic and smart z-stacks (plan §4.2, P3.03, ADR-0042): the workflows
//! `autofocus`, `z_stack` and `smart_stack`, each served as a Thing of its own, by its ID, and
//! run from the Control tab's `a`, by P3.05's parasitic z, and by M4's scans at each field.
//!
//! - [`autofocus`]: the stage moved through z to where the frames are sharpest, by a sweep
//!   while the camera streams or by steps ([`search`]), the curve of sharpness against z
//!   given back.
//! - [`stacks`]: planes a step apart into a stack dataset, and a smart stack's climb until a
//!   plane is in focus ([`smart`], [`judge`]).
//!
//! The sharpness is P3.01's ([`tetera_imaging::focus`], ADR-0040), compared only within one
//! search or one stack. The server installs this crate as the extension [`EXTENSION`]
//! (ADR-0015).

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

pub mod autofocus;
pub mod curve;
pub mod judge;
pub mod scope;
pub mod search;
pub mod settings;
pub mod smart;
pub mod stacks;
pub mod track;

#[cfg(test)]
mod synthetic;

pub use autofocus::ID as AUTOFOCUS;
pub use search::{Focus, Pass, Point, Probe, Sweep, Swept};
pub use settings::{AutofocusSettings, Mode, Origin, SmartStackSettings, ZStackSettings};
pub use stacks::{SMART_STACK, Z_STACK};

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-autofocus";

/// Registers this crate's three workflows, as the server installs it, as the extension
/// [`EXTENSION`].
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(autofocus::Autofocus::new()?))?;
    r.workflow(Arc::new(stacks::ZStack::new()?))?;
    r.workflow(Arc::new(stacks::SmartStack::new()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;
    use tetera_ext_api::workflow::Category;

    #[test]
    fn it_installs_as_an_extension_registering_its_three_workflows() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-autofocus", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        let ids: Vec<(&str, Category, &str)> = (registrar.workflows().iter())
            .map(|(id, w)| (id, w.item.descriptor().category, w.by.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("autofocus", Category::Focus, EXTENSION),
                ("smart_stack", Category::Scan, EXTENSION),
                ("z_stack", Category::Scan, EXTENSION),
            ]
        );
        assert!(registrar.nodes().is_empty());
    }
}
