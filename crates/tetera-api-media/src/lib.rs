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
//!
//! A stream's first bytes go as it opens, so that a proxy that holds a response's headers
//! until its first bytes, as Vite's does, passes them on at once. The capture buffer's
//! captures are saved as datasets by P1.24's capture, and datasets' thumbnails are P1.19's
//! `captures/{id}/thumbnail` (P1.23's notes).

mod feed;
mod preview;
mod socket;

use tetera_acquire::Acquisition;
use tetera_api_core::{Host, ThingSet, names};

pub use feed::{BOUNDARY, LORES_SIZE, MJPEG_RATE, StreamName};
pub use preview::{CAPTURE_MARGIN, Capture, GRAB_TIMEOUT, StreamInfo};

/// The Things this crate serves for `host`: [`names::PREVIEW`], over the acquisition among
/// its services, if the instrument has a camera; none otherwise, as with no camera there is
/// no live image.
pub fn things(host: &Host) -> ThingSet {
    let Some(acquisition) = host.services().get::<Acquisition>() else {
        tracing::info!("no `{}`: the host holds no acquisition", names::PREVIEW);
        return ThingSet::new();
    };
    if acquisition.camera().is_none() {
        tracing::info!("no `{}`: the instrument has no camera", names::PREVIEW);
        return ThingSet::new();
    }
    let thing = preview::PreviewThing::new(host, acquisition);
    ThingSet::new().thing(names::PREVIEW, thing)
}
