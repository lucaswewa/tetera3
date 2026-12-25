//! The extensions' Things, L4 (plan §4.4, ADR-0015): `extensions`, the extensions installed
//! and what each registry holds. The server calls one entry point, [`things`].
//!
//! M1's Thing, moved here from `tetera-api-system` by M2's kickoff, until P2.14 adds the
//! packages installed beside it (docs/phases/m2.md).

mod extensions;

use tetera_api_core::{Host, ThingSet, names};

/// The Things this crate serves for `host`: `extensions`, over the host's registries.
pub fn things(host: &Host) -> ThingSet {
    ThingSet::new().thing(names::EXTENSIONS, extensions::ExtensionsThing::new(host))
}
