//! The Gallery's API (ADR-0021): the `gallery` Thing, and the routes beside it that give a
//! dataset's files, ported from microscope's `gallery` Thing and data route (its ADR-0026)
//! and Tetera's `datasets` Thing, over the data API's [`Store`](tetera_data_api::Store).
//!
//! - **[`gallery`]:** the card types, `card_types`, and the actions on many datasets at once,
//!   `bulk_actions`; `list_data`, the datasets a page at a time, the newest first, filtered
//!   by card type; a dataset's `details`, and its `frames`; `delete_data` and
//!   `delete_all_data`; and `changed`, every change to what the store holds.
//! - **[`routes`]:** under `/api/v1/captures/{id}`, for every dataset whatever its kind, as
//!   OpenFlexure's API names them: `DELETE` it; its `zip`, written as it is sent
//!   ([`archive`]); its `metadata`; its `thumbnail`; a frame's raw pixels and its preview;
//!   and its artifacts by name.
//!
//! A dataset's card comes from the card types the extensions registered, or its kind's
//! standard type ([`card_for`](tetera_data_api::card_for)), and each [`Entry`] the gallery
//! lists says where its files are, so the app builds no path itself.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_api_core::Host;
//! use tetera_ext_api::Registrar;
//! use tetera_ext_api::core::Clock;
//! use tetera_ext_api::job::FakeJobService;
//! use tetera_ext_api::workflow::fake::FakeInstrument;
//!
//! let bench = FakeInstrument::new();
//! let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
//! let jobs = Arc::new(FakeJobService::new(clock.clone()));
//! let host = Host::builder(Arc::new(Registrar::new()), bench.instrument(), jobs, clock).build();
//! let set = tetera_api_data::things(&host);
//! assert_eq!(set.names(), ["gallery"]);
//! assert!(set.has_routes());
//! ```

pub mod archive;
pub mod entry;
pub mod gallery;
mod library;
pub mod routes;

pub use archive::Metadata;
pub use entry::{Entry, Links};
pub use gallery::GalleryThing;
pub use library::MAX_FRAMES;

use library::Library;
use std::sync::Arc;
use tetera_api_core::{Host, ThingSet, names};

/// What this crate serves for `host`: the `gallery` Thing ([`names::GALLERY`]) over its
/// store, showing datasets with the card types its registrar holds, and the routes of a
/// dataset's files beside it ([`routes`]).
pub fn things(host: &Host) -> ThingSet {
    let registered = (host.registrar().card_types().iter())
        .map(|(_, registered)| registered.item.clone())
        .collect();
    let library = Arc::new(Library::new(host.store().clone(), registered));
    ThingSet::new()
        .thing(names::GALLERY, GalleryThing::new(library.clone()))
        .routes(routes::router(library))
}
