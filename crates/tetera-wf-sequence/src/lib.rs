//! Sequences (plan §4.2, P4.06, ADR-0050): the workflow `sequence`, OpenFlexure's timelapse,
//! served as a Thing of its own, by its ID: a frame at each interval for a while,
//! autofocused first if asked, into one dataset whose frames each stand at their point.
//!
//! - [`settings`]: what a run takes: the interval, the duration, the autofocus and its range,
//!   and the dataset's name;
//! - [`schedule`]: when each point is due, and which are skipped once their intervals pass:
//!   a point runs within its own interval or not at all, and is never caught up;
//! - [`record`]: the record a sequence keeps of how it ran, `sequence.json`, and what its run
//!   gives back, a [`SequenceOutput`];
//! - [`cards`]: how the Gallery shows a sequence, frame by frame with a slider.
//!
//! A run waits for each point on the job's clock, runs `autofocus` by its ID first if asked,
//! and takes the point's frame: snapped, or the preview's while the camera streams. A thread
//! beside it writes the frames behind it, in order, each with its preview as a capture's is
//! made ([`tetera_wf_capture::preview`]), at most [`QUEUE`] waiting, so that writing delays
//! no point. A failed autofocus is said, and the frame is taken all the same; any other
//! failure, or a cancel, ends the sequence, which keeps every frame it took.
//!
//! The server installs it as the extension [`EXTENSION`] (ADR-0015).
//!
//! ```
//! use tetera_ext_api::{About, Registrar, extension, version};
//!
//! let mut registrar = Registrar::new();
//! let about = About::new(tetera_wf_sequence::EXTENSION, "Sequences", version::version());
//! registrar
//!     .install(&extension::from_fn(about, tetera_wf_sequence::register))
//!     .unwrap();
//! assert_eq!(registrar.workflows().ids(), ["sequence"]);
//! ```

mod behind;
pub mod cards;
pub mod record;
pub mod schedule;
pub mod settings;
mod workflow;

pub use behind::{QUEUE, preview_name};
pub use record::{RECORD, SequenceOutput, SequenceRecord};
pub use settings::SequenceSettings;

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.wf-sequence";

/// The workflow's ID, which names its Thing, its jobs' kind and its datasets' workflow.
pub const ID: &str = "sequence";

/// The workflow each point's autofocus runs, by its ID: P3.03's, or an extension's in its
/// place.
pub const AUTOFOCUS: &str = "autofocus";

/// Registers the workflow `sequence` and its card type, as the server installs them, as
/// the extension [`EXTENSION`].
pub fn register(r: &mut Registrar) -> Result<()> {
    r.workflow(Arc::new(workflow::Sequence::new()?))?;
    r.card_type(cards::card_type())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension_registering_the_sequence_its_card_and_no_node() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, "tetera-wf-sequence", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert_eq!(registrar.workflows().ids(), [ID]);
        assert_eq!(registrar.card_types().ids(), [cards::SEQUENCE_CARD]);
        assert!(registrar.nodes().is_empty());
    }
}
