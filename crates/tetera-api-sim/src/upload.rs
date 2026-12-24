//! A picture, uploaded to be laid on the slide: `PUT /api/v1/simulation/sample_image`, the
//! file's bytes as the request's body, beside the read-only property of the same name that
//! shows it (ADR-0021).
//!
//! - **An endpoint of the Thing's own,** not an action: an action's input is JSON, so the
//!   picture would come as base64, a third larger, and teta-wot keeps an invocation's input
//!   in its record, returned with every poll for as long as the record is kept.
//! - **Not a route beside the Things,** as the gallery's are: the picture is the
//!   simulation's, served only while it is, under its path, and listed in its Thing
//!   Description's links, `rel` `edit-media`, typed as what a `GET` of it gives, JSON.
//! - **It answers as routes do,** with what the slide shows of the picture as JSON, or a
//!   problem of ours (`error::Problem`): 422 for a body that isn't a picture, or too large.

use crate::slide::PictureInfo;
use crate::thing::{SAMPLE_IMAGE, Simulation};
use serde::Deserialize;
use std::sync::Arc;
use teta_wot::http::Endpoint;
use teta_wot::http::axum::Json;
use teta_wot::http::axum::body::{Body, to_bytes};
use teta_wot::http::axum::extract::Query;
use teta_wot::http::axum::extract::rejection::QueryRejection;
use tetera_api_core::error::Problem;
use tetera_core::Error;

/// The most bytes an uploaded picture's file may hold: 256 MiB, enough for the most pixels a
/// picture may have, uncompressed.
pub const MOST_UPLOAD_BYTES: usize = 256 << 20;

/// The longest name a picture may be uploaded with, in characters.
pub const MOST_NAME: usize = 255;

/// What the upload's query may say.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    /// The picture's name, to be shown: its file's, as a rule.
    name: Option<String>,
}

/// The endpoint, as the Thing's definition adds it.
pub(crate) fn endpoint() -> Endpoint<Simulation> {
    Endpoint::new("put", SAMPLE_IMAGE, |thing: Arc<Simulation>| {
        move |named: Result<Query<Named>, QueryRejection>, body: Body| {
            let thing = thing.clone();
            async move { upload(thing, named, body).await }
        }
    })
    .description(
        "Lays a picture on the simulated slide, and puts the slide on the stage. The body is \
         the file's bytes, PNG, JPEG or TIFF, known by what they hold, of 256 MiB and 2²⁵ \
         pixels at most; the query's `name`, if given, is shown with it. It answers with \
         what `sample_image` then shows, or a problem: 422 for a body that isn't such a \
         picture.",
    )
    .name("upload_sample_image")
    // What a `GET` of the link gives, `sample_image`'s value, is JSON, as the upload's answer
    // is: OpenAPI takes the link's type for the answer's.
    .link("edit-media", Some("application/json"))
}

/// Lays the picture `body` holds on `thing`'s slide, uploaded as `named` names it.
async fn upload(
    thing: Arc<Simulation>,
    named: Result<Query<Named>, QueryRejection>,
    body: Body,
) -> Result<Json<PictureInfo>, Problem> {
    let Query(Named { name }) = named
        .map_err(|e| Error::invalid_argument(format!("the upload's query: {}", e.body_text())))?;
    if let Some(name) = &name
        && name.chars().count() > MOST_NAME
    {
        return Err(Error::invalid_argument(format!(
            "a picture's name of {} characters: {MOST_NAME} at most",
            name.chars().count()
        ))
        .into());
    }
    let bytes = to_bytes(body, MOST_UPLOAD_BYTES).await.map_err(|e| {
        Error::invalid_argument(format!(
            "the picture's file can't be read: {e}; it may hold {} MiB at most",
            MOST_UPLOAD_BYTES >> 20
        ))
    })?;
    let laid = tokio::task::spawn_blocking(move || thing.upload(&bytes, name))
        .await
        .map_err(|e| Error::internal(format!("laying the picture failed: {e}")))?;
    Ok(Json(laid?))
}
