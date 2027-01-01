//! The live mosaics of the scans being written (P4.05, docs/phases/m4.md), under the root
//! `mosaics`: each scan's frames placed by the stage on a mosaic that grows as it is written
//! ([`tetera_stitch::live`]), its tiles developed through the calibration sets among the
//! host's services. With a camera or without: the routes read the store alone.
//!
//! | Route | Answer |
//! |---|---|
//! | `GET mosaics/{dataset}` | The scan's latest drawing, JPEG, at most [`LONGEST`] pixels on its longer side. [`FRAMES`] says how many of the scan's frames it holds, so that a drawing can be told from a newer one |
//! | `GET mosaics/{dataset}/tiles` | What it holds, and where each tile lies in its pixels, to outline them: an [`Outline`], as JSON |
//!
//! Neither is ever kept (`no-store`): each fetch draws what the store has added since the last
//! drawing. Not found, a 404, before a scan's first frame is drawn, and for a dataset that
//! isn't a scan being written or among the last [`KEPT`] to finish. Every answer says
//! `nosniff`, and errors are problem details (`tetera_api_core::error`).
//!
//! The live preview adds no stream: the app fetches a scan's mosaic again when the `gallery`
//! Thing's `changed` names the scan. What the preview says goes to the log, with its scan as
//! the field `dataset`: a frame passed by, or a drawing that failed, as a warning, and the
//! scan goes on.

use std::sync::Arc;
use teta_wot::http::axum::extract::rejection::PathRejection;
use teta_wot::http::axum::extract::{Path, State};
use teta_wot::http::axum::http::{HeaderName, HeaderValue, header};
use teta_wot::http::axum::middleware::map_response;
use teta_wot::http::axum::response::{IntoResponse, Response};
use teta_wot::http::axum::routing::get;
use teta_wot::http::axum::{Json, Router};
use tetera_api_core::Host;
use tetera_api_core::error::Problem;
use tetera_ext_api::core::{Error, Id, Result};
use tetera_ext_api::data::Dataset;
use tetera_stitch::live::{Drawing, Live, Said};
use tetera_store::calibration::Calibrations;

pub use tetera_stitch::live::{KEPT, LONGEST, Outline, Passed, Placed};

/// The routes' root, under the API's prefix (`tetera_api_core::names::ROUTES`).
pub const ROOT: &str = "mosaics";

/// The header that says how many of the scan's frames a drawing holds, its first: a newer
/// drawing holds more.
pub const FRAMES: &str = "mosaic-frames";

/// The routes of `host`'s live mosaics: the scans of its store, followed as they are written,
/// their tiles developed through the calibration sets among its services, or as a capture's
/// preview is if it holds none. Always some: they need no device.
pub fn routes(host: &Host) -> Option<Router> {
    let calibrations = host.services().get::<Calibrations>();
    let live = Live::new(host.store().clone(), calibrations, log);
    if let Err(e) = live.follow() {
        tracing::warn!(
            "the live mosaics can't follow the scans as they are written, and draw each only \
             when it is asked for: {e}"
        );
    }
    Some(router(live))
}

/// The routes over `live`, as a crate's routes are written: without the API's prefix.
fn router(live: Arc<Live>) -> Router {
    Router::new()
        .route("/mosaics/{dataset}", get(mosaic))
        .route("/mosaics/{dataset}/tiles", get(tiles))
        .layer(map_response(nosniff))
        .with_state(live)
}

/// `said`, to the log: trouble as a warning, else as `info`; with the scan it is of, if it is
/// of one, as the field `dataset`, as what P4.03's development says doesn't name it.
fn log(said: Said) {
    let Said {
        dataset,
        trouble,
        text,
    } = said;
    match (dataset, trouble) {
        (Some(dataset), true) => tracing::warn!(%dataset, "{text}"),
        (Some(dataset), false) => tracing::info!(%dataset, "{text}"),
        (None, true) => tracing::warn!("{text}"),
        (None, false) => tracing::info!("{text}"),
    }
}

/// `GET mosaics/{dataset}`: the scan's latest drawing, as JPEG.
async fn mosaic(
    State(live): State<Arc<Live>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let drawing = drawing(live, path).await?;
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (
            HeaderName::from_static(FRAMES),
            drawing.outline.frames.into(),
        ),
    ];
    Ok((headers, drawing.jpeg.to_vec()).into_response())
}

/// `GET mosaics/{dataset}/tiles`: what the scan's latest drawing holds, and where its tiles
/// lie, as JSON.
async fn tiles(
    State(live): State<Arc<Live>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let outline = drawing(live, path).await?.outline;
    let headers = [
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (HeaderName::from_static(FRAMES), outline.frames.into()),
    ];
    Ok((headers, Json(outline)).into_response())
}

/// The drawing of the scan `path` names, caught up, off the async threads.
async fn drawing(
    live: Arc<Live>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Drawing, Problem> {
    let id = dataset_id(&found(path)?)?;
    let done = tokio::task::spawn_blocking(move || live.drawing(id)).await;
    let done = done.map_err(|e| Error::internal(format!("a live mosaic's drawing ended: {e}")))?;
    Ok(done?)
}

/// `answer`, which says that its content is of the type it says, and no other.
async fn nosniff(mut answer: Response) -> Response {
    let nosniff = HeaderValue::from_static("nosniff");
    (answer.headers_mut()).insert(header::X_CONTENT_TYPE_OPTIONS, nosniff);
    answer
}

/// The dataset a path's `{dataset}` names: not found if it names none, as one that isn't an
/// ID doesn't (`tetera-api-data`'s routes).
fn dataset_id(id: &str) -> Result<Id<Dataset>> {
    id.parse()
        .map_err(|_| Error::not_found(format!("there's no dataset `{id}`")))
}

/// What a path's extractor gave, or not found, as a path no route answers is.
fn found<T>(path: std::result::Result<Path<T>, PathRejection>) -> Result<T> {
    path.map(|Path(parts)| parts)
        .map_err(|e| Error::not_found(format!("there's nothing there: {e}")))
}
