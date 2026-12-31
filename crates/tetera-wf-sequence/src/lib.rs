//! Sequences (plan §4.2, P4.06, docs/phases/m4.md): the workflow `sequence`, OpenFlexure's
//! timelapse, served as a Thing of its own, by its ID: a capture at each interval for a while,
//! autofocused first if asked, into one dataset whose frames are each at their point.
//!
//! A skeleton until P4.06: [`register`] registers nothing yet. The server installs it as the
//! extension [`EXTENSION`] (ADR-0015), so the workflow is there once P4.06 fills it in, with no
//! change to the server.

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-sequence";

/// Registers what this crate provides, as the server installs it, as the extension
/// [`EXTENSION`]: nothing until P4.06, then `sequence` and its card type.
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_at_most_the_sequence_and_no_node() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-sequence", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        // P4.06's `sequence`, which may be there or not yet.
        let ids = registrar.workflows().ids();
        assert!(ids.iter().all(|id| *id == "sequence"), "{ids:?}");
        assert!(registrar.nodes().is_empty());
    }
}
