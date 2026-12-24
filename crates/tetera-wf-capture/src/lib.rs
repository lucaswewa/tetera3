//! The capture workflow, `capture` (P1.24): a full-resolution raw frame into a dataset,
//! with its record, a preview JPEG and a thumbnail, flashing the light if asked; or a burst
//! of frames, as fast as the camera gives them. And their card types, a capture's and a
//! burst's. All registered through `tetera-ext-api` (plan §4.2), as the extension
//! [`EXTENSION`].
//!
//! - [`settings`]: what a run takes: how many frames, the dataset's name, and the flash;
//! - [`preview`]: a frame's preview and thumbnail, shown as the live image is;
//! - [`cards`]: how the Gallery shows a capture and a burst;
//! - the workflow itself, whose run gives back a [`CaptureOutput`]: the dataset it wrote,
//!   which the Gallery lists, and what of it can be downloaded.
//!
//! A capture takes its frame through the acquisition's capture buffer, so the app's live
//! image flashes as it does (P1.23), and a burst reads the frame bus losslessly
//! (ADR-0023). A workflow's context can't reach the acquisition, so the server installs
//! this crate's workflow once the acquisition has started, with [`register_with`]; and
//! [`register`], which the server's built-in providers call, registers nothing.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_acquire::Acquisition;
//! use tetera_ext_api::core::Result;
//! use tetera_ext_api::semver::Version;
//! use tetera_ext_api::{About, Registrar, extension};
//!
//! /// Installs `capture` on `acquisition`, as the server does once it has started it.
//! fn install(registrar: &mut Registrar, acquisition: Arc<Acquisition>) -> Result<()> {
//!     let version = Version::new(0, 1, 0);
//!     let about = About::new(tetera_wf_capture::EXTENSION, "The capture workflow", version);
//!     let register = tetera_wf_capture::register_with(acquisition);
//!     registrar.install(&extension::from_fn(about, register))
//! }
//! ```

pub mod cards;
pub mod preview;
pub mod settings;
mod workflow;

pub use settings::CaptureSettings;
pub use workflow::{CaptureOutput, QUEUED, SLACK};

use std::sync::Arc;
use tetera_acquire::Acquisition;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The workflow's ID, which names its Thing, its jobs' kind and its datasets' workflow.
pub const ID: &str = "capture";

/// The extension's ID, as the server installs it (ADR-0015).
pub const EXTENSION: &str = "tetera.wf-capture";

/// The name of a capture's preview, which its card opens.
pub const PREVIEW: &str = "preview.jpg";

/// Registers nothing. The server installs this crate's workflow and card types with
/// [`register_with`], once the acquisition has started, rather than among its built-in
/// providers: the workflow takes its frames through the acquisition, which they come before.
pub fn register(r: &mut Registrar) -> Result<()> {
    let _ = r;
    Ok(())
}

/// What registers the workflow `capture`, taking its frames through `acquisition`, and its
/// two card types, as the extension [`EXTENSION`]: for
/// [`extension::from_fn`](tetera_ext_api::extension::from_fn), once the acquisition has
/// started. It registers no node, as the engine has taken the registrar's nodes by then.
pub fn register_with(
    acquisition: Arc<Acquisition>,
) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| {
        r.workflow(Arc::new(workflow::Capture::new(acquisition.clone())?))?;
        cards::card_types()
            .into_iter()
            .try_for_each(|card_type| r.card_type(card_type))
    }
}
