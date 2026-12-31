//! The media Thing, `preview` (ADR-0021, ADR-0023): the live image's streams, its frames as
//! JPEG, and the capture buffer, over the acquisition the host holds among its services
//! (P1.15), when the instrument has a camera.
//!
//! - **Its MJPEG streams,** `mjpeg_stream` and `lores_mjpeg_stream`, as OpenFlexure names
//!   them: the preview within 1920 × 1280 and within 320 × 240, as a browser's `<img>` shows
//!   them. Each is one preview session, whoever watches it: the first to watch starts it, and
//!   it stops once the last has gone.
//! - **Its WebSocket,** `stream`: ADR-0023's preview protocol, a session for each client at
//!   its own size, region, quality and rate, paced by its acknowledgements and lowered on a
//!   slow link.
//! - **Its frames as JPEG:** `grab_jpeg`, a stream's next preview, and `grab_jpeg_size`, its
//!   size.
//! - **The capture buffer:** `capture_to_memory`, `clear_buffers` and `captures`; and
//!   `captured`, told as each capture is taken, whoever asked for it, which the app's live
//!   image flashes at.
//! - **Turning the stream off,** `stop_streaming`, and on again, `start_streaming`: the
//!   streams open stay open while it is off, sent nothing. `stream_active` says whether it is
//!   on, and `streams` what each stream open does.
//! - **The node in the live view** (P2.24, ADR-0034): `live_node`, any registered node that
//!   takes an image and gives one, an extension's among them, run on every preview after it
//!   is resized and before the display transform; kept in the settings store; and taken out
//!   if it fails, as `live_node_error` says. The Thing makes the preview's recipe, P1.14's
//!   with the node in it, in place of the server's.
//!
//! A stream's first bytes go as it opens, so that a proxy that holds a response's headers
//! until its first bytes, as Vite's does, passes them on at once. The capture buffer's
//! captures are saved as datasets by P1.24's capture, and datasets' thumbnails are P1.19's
//! `captures/{id}/thumbnail` (P1.23's notes).
//!
//! Beside the Thing, the routes of the scans' live mosaics, [`mosaic`] (P4.05), under the root
//! `mosaics`: a scan's frames placed by the stage as it is written, whether the instrument has
//! a camera or not.

mod feed;
mod live;
// Declared here by M4's kickoff, so that P4.05 owns only its own folder (plan §7.3).
pub mod mosaic;
mod preview;
mod socket;

use tetera_acquire::Acquisition;
use tetera_api_core::{Host, ThingSet, names};

pub use feed::{BOUNDARY, LORES_SIZE, MJPEG_RATE, StreamName};
pub use live::{LIVE_STEP, LiveNode, LiveNodeError, LiveNodeInfo};
pub use preview::{CAPTURE_MARGIN, Capture, GRAB_TIMEOUT, StreamInfo};

/// The Things and routes this crate serves for `host`: [`names::PREVIEW`], over the
/// acquisition among its services, if the instrument has a camera, and none otherwise, as with
/// no camera there is no live image; and the live mosaics' routes ([`mosaic`]), with a camera
/// or without.
pub fn things(host: &Host) -> ThingSet {
    let mut set = ThingSet::new();
    if let Some(routes) = mosaic::routes(host) {
        set = set.routes(routes);
    }
    let Some(acquisition) = host.services().get::<Acquisition>() else {
        tracing::info!("no `{}`: the host holds no acquisition", names::PREVIEW);
        return set;
    };
    if acquisition.camera().is_none() {
        tracing::info!("no `{}`: the instrument has no camera", names::PREVIEW);
        return set;
    }
    let thing = preview::PreviewThing::new(host, acquisition);
    set.thing(names::PREVIEW, thing)
}
