//! The live mosaics' route (P4.05, docs/phases/m4.md): `GET /api/v1/mosaics/{dataset}`, the
//! latest drawing of a scan as it is written, each frame placed by its stage position
//! (`tetera-stitch`'s `live`), as JPEG. It is served whether the instrument has a camera or
//! not, and its root, `mosaics`, is in [`names::ROUTES`](tetera_api_core::names::ROUTES), so
//! that no workflow takes it.
//!
//! A stub until P4.05: [`routes`] gives none.

use teta_wot::http::axum::Router;
use tetera_api_core::Host;

/// The routes of `host`'s live mosaics, if it serves any: none until P4.05.
pub fn routes(_host: &Host) -> Option<Router> {
    None
}
