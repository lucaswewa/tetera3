//! The routes beside the `gallery` Thing (ADR-0021): a dataset's files, by its ID, under
//! `/api/v1/captures/{id}`, whatever its kind, as OpenFlexure's API names a capture's.
//!
//! | Route | Answer |
//! |---|---|
//! | `DELETE captures/{id}` | 204; the dataset deleted, with its results |
//! | `GET captures/{id}/zip` | the dataset as a ZIP ([`archive`](crate::archive)) |
//! | `GET captures/{id}/metadata` | its records, as `metadata.json` in the ZIP holds them |
//! | `GET captures/{id}/thumbnail` | its thumbnail |
//! | `GET captures/{id}/frames/{index}` | a frame's pixels, raw, as the ZIP holds them |
//! | `GET captures/{id}/frames/{index}/preview` | a frame's preview |
//! | `GET captures/{id}/artifacts/{name}` | an artifact, by its name, whatever its case |
//! | `GET captures/{id}/artifacts/{part}` | a part of an artifact in parts, by its name, whatever its case |
//!
//! **A part is beside its artifact** (ADR-0047): its name, slashes and all, follows
//! `artifacts/`, so a deep-zoom viewer given `…/artifacts/mosaic.dzi` finds
//! `…/artifacts/mosaic_files/12/3_4.jpeg`. A name without a slash is an artifact's; one with
//! slashes a part's, whose first file name is the folder of one of the dataset's artifacts in
//! parts. A part's type is its extension's ([`part_type`]).
//!
//! What isn't there is a 404, as an ID that isn't one is, a frame past the last, and a name
//! no artifact or part has, such as one that would climb out of the dataset (microscope's
//! data route answered so): an artifact is found among the dataset's by its name, never as a
//! file, and a part only by a name the data API takes as one. A dataset being written can't
//! be deleted: 409. Every answer says `nosniff`, and errors are problem details
//! (`tetera_api_core::error`). A frame, an artifact, a part and a thumbnail never change
//! once they are there, so they may be kept; a ZIP and the metadata may, while the dataset
//! is written, so they aren't.

use crate::archive::{Archive, Metadata};
use crate::library::{Library, named, preview_of};
use std::fmt::Write as _;
use std::sync::Arc;
use teta_wot::http::axum::Router;
use teta_wot::http::axum::extract::rejection::PathRejection;
use teta_wot::http::axum::extract::{Path, State};
use teta_wot::http::axum::http::{HeaderValue, StatusCode, header};
use teta_wot::http::axum::middleware::map_response;
use teta_wot::http::axum::response::{IntoResponse, Response};
use teta_wot::http::axum::routing::{delete, get};
use tetera_api_core::API_PREFIX;
use tetera_api_core::error::Problem;
use tetera_core::{Error, Id, Result};
use tetera_data_api::name::same_name;
use tetera_data_api::{Artifact, Dataset};

/// The routes' root, under the API's prefix: `captures`, as OpenFlexure's API has it, for
/// every dataset.
pub const ROOT: &str = "captures";

/// How long what never changes may be kept: a year.
const KEPT: &str = "private, max-age=31536000, immutable";

/// The routes, over `library`, as a crate's routes are written: without the API's prefix.
pub(crate) fn router(library: Arc<Library>) -> Router {
    Router::new()
        .route("/captures/{id}", delete(remove))
        .route("/captures/{id}/zip", get(zip))
        .route("/captures/{id}/metadata", get(metadata))
        .route("/captures/{id}/thumbnail", get(thumbnail))
        .route("/captures/{id}/frames/{index}", get(frame_pixels))
        .route("/captures/{id}/frames/{index}/preview", get(frame_preview))
        .route("/captures/{id}/artifacts/{*name}", get(artifact_or_part))
        .layer(map_response(nosniff))
        .with_state(library)
}

/// Where dataset `id` is: what `DELETE` deletes.
pub(crate) fn dataset(id: Id<Dataset>) -> String {
    format!("{API_PREFIX}/{ROOT}/{id}")
}

/// Where dataset `id`'s ZIP is.
pub(crate) fn archive(id: Id<Dataset>) -> String {
    format!("{}/zip", dataset(id))
}

/// Where dataset `id`'s metadata is.
pub(crate) fn metadata_of(id: Id<Dataset>) -> String {
    format!("{}/metadata", dataset(id))
}

/// Where dataset `id`'s thumbnail is.
pub(crate) fn thumbnail_of(id: Id<Dataset>) -> String {
    format!("{}/thumbnail", dataset(id))
}

/// Where frame `index` of dataset `id` is, raw.
pub(crate) fn frame(id: Id<Dataset>, index: u64) -> String {
    format!("{}/frames/{index}", dataset(id))
}

/// Where frame `index` of dataset `id`'s preview is.
pub(crate) fn preview(id: Id<Dataset>, index: u64) -> String {
    format!("{}/frames/{index}/preview", dataset(id))
}

/// Where dataset `id`'s frames' previews are, with `{index}` for a frame's number.
pub(crate) fn preview_template(id: Id<Dataset>) -> String {
    format!("{}/frames/{{index}}/preview", dataset(id))
}

/// Where dataset `id`'s artifact `name` is.
pub(crate) fn artifact(id: Id<Dataset>, name: &str) -> String {
    format!("{}/artifacts/{}", dataset(id), segment(name))
}

/// `text` as one segment of a URL's path: every byte but ASCII letters, digits and `-._~`
/// percent-encoded, as RFC 3986 leaves them.
pub(crate) fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The media type of a part named `name` (ADR-0047), by its extension, whatever its case:
/// `application/octet-stream` for one it doesn't know.
pub(crate) fn part_type(name: &str) -> &'static str {
    let file = name.rsplit('/').next().unwrap_or(name);
    let extension = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("tif" | "tiff") => "image/tiff",
        Some("json") => "application/json",
        Some("xml" | "dzi") => "application/xml",
        Some("csv") => "text/csv",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// A download's `Content-Disposition`, named `name`: an ASCII name for old clients, and the
/// name itself, in UTF-8, for the rest (RFC 6266).
pub(crate) fn attachment(name: &str) -> String {
    let plain: String = (name.chars())
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | ' ' | '.' | '-' | '_' | '(' | ')' => c,
            _ => '_',
        })
        .collect();
    format!(
        "attachment; filename=\"{plain}\"; filename*=UTF-8''{}",
        segment(name)
    )
}

/// `answer`, which says that its content is of the type it says, and no other.
async fn nosniff(mut answer: Response) -> Response {
    let nosniff = HeaderValue::from_static("nosniff");
    (answer.headers_mut()).insert(header::X_CONTENT_TYPE_OPTIONS, nosniff);
    answer
}

/// `work`, off the async threads.
async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> std::result::Result<T, Problem> {
    let done = tokio::task::spawn_blocking(work).await;
    let done = done.map_err(|e| Error::internal(format!("a route's work ended: {e}")))?;
    Ok(done?)
}

/// The dataset a path's `{id}` names: [`ErrorKind::NotFound`](tetera_core::ErrorKind) if it
/// names none, as one that isn't an ID doesn't.
fn dataset_id(id: &str) -> Result<Id<Dataset>> {
    id.parse()
        .map_err(|_| Error::not_found(format!("there's no dataset `{id}`")))
}

/// The dataset and the frame a path's `{id}` and `{index}` name.
fn frame_at(id: &str, index: &str) -> Result<(Id<Dataset>, u64)> {
    let id = dataset_id(id)?;
    let index = index
        .parse()
        .map_err(|_| Error::not_found(format!("dataset {id} has no frame `{index}`")))?;
    Ok((id, index))
}

/// What a path's extractor gave, or not found, as a path no route answers is.
fn found<T>(path: std::result::Result<Path<T>, PathRejection>) -> Result<T> {
    path.map(|Path(parts)| parts)
        .map_err(|e| Error::not_found(format!("there's nothing there: {e}")))
}

/// A file of `media_type`, `bytes`, which never changes.
fn kept_file(media_type: &str, bytes: Vec<u8>) -> Response {
    let media_type = HeaderValue::from_str(media_type)
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    let headers = [
        (header::CONTENT_TYPE, media_type),
        (header::CACHE_CONTROL, HeaderValue::from_static(KEPT)),
    ];
    (headers, bytes).into_response()
}

/// A download, `name`, of `media_type`.
fn download(
    media_type: &'static str,
    name: &str,
    cache: &'static str,
) -> [(header::HeaderName, String); 3] {
    [
        (header::CONTENT_TYPE, media_type.to_owned()),
        (header::CONTENT_DISPOSITION, attachment(name)),
        (header::CACHE_CONTROL, cache.to_owned()),
    ]
}

/// `DELETE captures/{id}`: deletes the dataset, with its frames, artifacts and results.
async fn remove(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<StatusCode, Problem> {
    let id = dataset_id(&found(path)?)?;
    run(move || library.store().delete(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET captures/{id}/zip`: the dataset as a ZIP, written as it is sent.
async fn zip(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let id = dataset_id(&found(path)?)?;
    let archive = run(move || Archive::new(library.read(id)?)).await?;
    let name = format!("{}.zip", archive.dataset().name);
    let headers = download("application/zip", &name, "no-store");
    Ok((headers, archive.body()).into_response())
}

/// `GET captures/{id}/metadata`: the dataset's records, as the ZIP's `metadata.json`.
async fn metadata(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let id = dataset_id(&found(path)?)?;
    let metadata = run(move || Metadata::of(library.read(id)?.as_ref())).await?;
    let json = serde_json::to_vec_pretty(&metadata)
        .map_err(|e| Error::internal(format!("dataset {id}'s metadata isn't JSON: {e}")))?;
    let name = format!("{}.json", metadata.dataset.name);
    let headers = download("application/json", &name, "no-store");
    Ok((headers, json).into_response())
}

/// `GET captures/{id}/thumbnail`: the dataset's thumbnail.
async fn thumbnail(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<String>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let id = dataset_id(&found(path)?)?;
    let (artifact, bytes) = run(move || {
        let reader = library.read(id)?;
        let none = || Error::not_found(format!("dataset {id} has no thumbnail"));
        let thumbnail = reader.dataset().thumbnail.ok_or_else(none)?;
        let artifacts = reader.artifacts()?;
        let artifact = (artifacts.into_iter()).find(|a| a.id == thumbnail);
        let artifact = artifact.ok_or_else(none)?;
        let bytes = reader.artifact_bytes(thumbnail)?;
        Ok((artifact, bytes))
    })
    .await?;
    Ok(kept_file(&artifact.media_type, bytes))
}

/// `GET captures/{id}/frames/{index}`: the frame's pixels, raw.
async fn frame_pixels(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<(String, String)>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let (id, index) = found(path)?;
    let (id, index) = frame_at(&id, &index)?;
    let (name, pixels) = run(move || {
        // Not found past the last frame, as the reader has it.
        let reader = library.read(id)?;
        Ok((reader.dataset().name.clone(), reader.pixels(index)?))
    })
    .await?;
    let name = format!("{name} {index:06}.raw");
    let headers = download("application/octet-stream", &name, KEPT);
    Ok((headers, pixels).into_response())
}

/// `GET captures/{id}/frames/{index}/preview`: the frame's preview.
async fn frame_preview(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<(String, String)>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let (id, index) = found(path)?;
    let (id, index) = frame_at(&id, &index)?;
    let (artifact, bytes) = run(move || {
        let reader = library.read(id)?;
        let artifacts = reader.artifacts()?;
        let preview = preview_of(&artifacts, reader.dataset(), index).cloned();
        let none = || Error::not_found(format!("frame {index} of dataset {id} has no preview"));
        let preview = preview.ok_or_else(none)?;
        let bytes = reader.artifact_bytes(preview.id)?;
        Ok((preview, bytes))
    })
    .await?;
    Ok(kept_file(&artifact.media_type, bytes))
}

/// `GET captures/{id}/artifacts/{name}`: the artifact named `name`, whatever its case; or, for
/// a name with slashes, the part of an artifact in parts that it names (ADR-0047).
async fn artifact_or_part(
    State(library): State<Arc<Library>>,
    path: std::result::Result<Path<(String, String)>, PathRejection>,
) -> std::result::Result<Response, Problem> {
    let (id, name) = found(path)?;
    let id = dataset_id(&id)?;
    if let Some((folder, _)) = name.split_once('/') {
        let folder = folder.to_owned();
        let bytes = run(move || {
            let reader = library.read(id)?;
            let none = || Error::not_found(format!("dataset {id} has no part `{name}`"));
            let parts = reader.parts()?;
            let parted = parts.iter().find(|p| same_name(&p.folder, &folder));
            let parted = parted.ok_or_else(none)?;
            reader
                .artifact_part(parted.artifact.id, &name)
                .map(|b| (part_type(&name), b))
        })
        .await?;
        return Ok(kept_file(bytes.0, bytes.1));
    }
    let (artifact, bytes): (Artifact, Vec<u8>) = run(move || {
        let reader = library.read(id)?;
        let artifacts = reader.artifacts()?;
        let artifact = named(&artifacts, &name).cloned();
        let none = || Error::not_found(format!("dataset {id} has no artifact `{name}`"));
        let artifact = artifact.ok_or_else(none)?;
        let bytes = reader.artifact_bytes(artifact.id)?;
        Ok((artifact, bytes))
    })
    .await?;
    Ok(kept_file(&artifact.media_type, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_segment_and_a_download_is_named_in_ascii_and_in_utf8() {
        assert_eq!(segment("preview.jpg"), "preview.jpg");
        assert_eq!(segment("a b/ä%"), "a%20b%2F%C3%A4%25");
        assert_eq!(segment("../x"), "..%2Fx");
        let named = attachment("Niere \"7\" ä.zip");
        assert_eq!(
            named,
            "attachment; filename=\"Niere _7_ _.zip\"; \
             filename*=UTF-8''Niere%20%227%22%20%C3%A4.zip"
        );
        assert!(HeaderValue::from_str(&named).is_ok());
        assert!(HeaderValue::from_str(&attachment("a\r\nb: c")).is_ok());
    }

    #[test]
    fn a_parts_type_is_its_extensions() {
        for (name, want) in [
            ("mosaic_files/12/3_4.jpeg", "image/jpeg"),
            ("mosaic_files/12/3_4.JPG", "image/jpeg"),
            ("t/a.png", "image/png"),
            ("t/a.webp", "image/webp"),
            ("t/a.tif", "image/tiff"),
            ("t/a.TIFF", "image/tiff"),
            ("v.zarr/zarr.json", "application/json"),
            ("t/a.xml", "application/xml"),
            ("t/a.dzi", "application/xml"),
            ("t/a.csv", "text/csv"),
            ("t/a.txt", "text/plain"),
            ("v.zarr/c/0/0", "application/octet-stream"),
            ("t.jpeg/raw", "application/octet-stream"),
            ("t/a.html", "application/octet-stream"),
            ("t/a.svg", "application/octet-stream"),
        ] {
            assert_eq!(part_type(name), want, "{name}");
        }
    }

    #[test]
    fn a_path_that_names_nothing_is_not_found() {
        use tetera_core::ErrorKind;
        let id = Id::<Dataset>::new();
        assert_eq!(dataset_id(&id.to_string()).unwrap(), id);
        assert_eq!(frame_at(&id.to_string(), "7").unwrap(), (id, 7));
        for (id, index) in [
            ("7", "0"),
            ("..", "0"),
            (&*id.to_string(), "-1"),
            (&*id.to_string(), "x"),
        ] {
            let missing = frame_at(id, index).unwrap_err();
            assert_eq!(missing.kind(), ErrorKind::NotFound, "{missing}");
        }
    }
}
