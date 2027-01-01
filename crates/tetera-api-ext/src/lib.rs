//! The extensions' Things, L4 (plan §4.4, ADR-0015, P2.14): `extensions`, the extensions
//! installed and what each registry holds, and the packages installed in the data root, what
//! came of each at this start and what the next will do; and the route a package is uploaded
//! to. The server calls one entry point, [`things`].
//!
//! - **The Thing** ([`names::EXTENSIONS`]): M1's `extensions` and `registered`, moved here
//!   from `tetera-api-system` by M2's kickoff; `workflows`, each workflow with its category
//!   ([`RegisteredWorkflow`], P4.07); and beside them the packages, from the
//!   [`Extensions`] among the host's services, P2.09's: `installed`, `plan`, `pending`,
//!   `restart_needed` and `upload`, and the actions `enable`, `disable` and `remove`. Each
//!   change is for the next start ([`packages`] has the values it serves).
//! - **The upload** ([`upload`]): `POST /api/v1/extensions/packages`, a package's bytes,
//!   checked under every guard of P2.09's and installed for the next start.
//!
//! A host without the packages, as a test's may be, has the Thing with no packages in it,
//! and no upload.
//!
//! ```no_run
//! # fn served(host: &tetera_api_core::Host) {
//! let set = tetera_api_ext::things(host);
//! assert_eq!(set.names(), ["extensions"]);
//! # }
//! ```

mod extensions;
pub mod packages;
pub mod upload;

pub use extensions::{RegisteredWorkflow, Upload, Which};
pub use upload::{PACKAGES, UPLOAD_LIMIT, Uploaded};

use std::sync::Arc;
use tetera_api_core::{Host, ThingSet, names};
use tetera_ext_host::Extensions;

/// The Things this crate serves for `host`: `extensions`, over the host's registries and the
/// packages among its services, and, if it has the packages, the route a package is
/// uploaded to, of [`UPLOAD_LIMIT`] bytes at most.
pub fn things(host: &Host) -> ThingSet {
    things_with(host, UPLOAD_LIMIT)
}

/// The same, with uploads of `limit` bytes at most.
fn things_with(host: &Host, limit: u64) -> ThingSet {
    let packages: Option<Arc<Extensions>> = host.services().get::<Extensions>();
    let thing = extensions::ExtensionsThing::new(host, packages.clone(), limit);
    let set = ThingSet::new().thing(names::EXTENSIONS, thing);
    match packages {
        Some(packages) => set.routes(upload::routes(packages, limit)),
        None => set,
    }
}

#[cfg(test)]
mod tests;
