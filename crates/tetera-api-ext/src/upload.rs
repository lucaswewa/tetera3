//! A package uploaded: `POST /api/v1/extensions/packages`, the package's bytes as the
//! request's body, received into the packages' incoming folder under a limit, installed for
//! the next start, and removed from the incoming folder (ADR-0028).
//!
//! - **A route the crate merges,** beside the `extensions` Thing, as Tetera's was: the body
//!   is streamed to a file, as a package may be far larger than an action's JSON input should
//!   carry, and nothing of it is kept in memory. Its URL and its limit are the Thing's
//!   `upload` property, so that a client needn't know them. Whoever may call the server may
//!   call it: the lab's token guards it as it guards every route merged (ADR-0033).
//! - **The bytes are untrusted until P2.09's guards have read them:** they go to a file of the
//!   route's own naming, and only `Extensions::install` reads them, every guard before a byte
//!   is unpacked.
//! - **It answers as routes do** (ADR-0021): with what was installed, as JSON, or a problem
//!   of ours, as `application/problem+json`. A package refused is the client's error, 422,
//!   and its problem names the guard that refused it, as `guard`, when one did; one the
//!   server can't take yet, as the same version again while its folder is kept until the
//!   next start, is busy, 409; a body past the limit is refused, 422, as P1.25's upload
//!   refuses one.
//!
//! Ported from Tetera's `crates/tetera-api/src/extensions.rs` (`upload` and `receive`).

use serde::{Deserialize, Serialize};
use std::io::{BufReader, ErrorKind as IoKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use teta_wot::http::axum::Router;
use teta_wot::http::axum::body::Body;
use teta_wot::http::axum::extract::State;
use teta_wot::http::axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use teta_wot::http::axum::response::{IntoResponse, Json, Response};
use teta_wot::http::axum::routing::post;
use tetera_api_core::error::{PROBLEM_JSON, Problem, problem_details};
use tetera_ext_api::core::{Error, ErrorKind, Result};
use tetera_ext_host::{Extensions, Install, Refusal};
use tokio::io::AsyncWriteExt;

/// The route a package is uploaded to, under the API's prefix: `/api/v1/extensions/packages`.
pub const PACKAGES: &str = "/extensions/packages";

/// The most bytes a package uploaded may hold, unless the server is built with another
/// limit: 2 GiB, as Tetera's. A package unpacks to at most 4 GiB (ADR-0028).
pub const UPLOAD_LIMIT: u64 = 2 << 30;

/// What an upload installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Uploaded {
    /// The extension's ID.
    pub id: String,
    /// The version installed.
    pub version: String,
    /// The package's SHA-256, in hex: its identity.
    pub sha256: String,
    /// Whether anything changed: false if the same package was installed already, with no
    /// removal asked for it to withdraw.
    pub changed: bool,
}

impl From<Install> for Uploaded {
    fn from(done: Install) -> Self {
        Self {
            id: done.id,
            version: done.version,
            sha256: done.sha256,
            changed: done.changed,
        }
    }
}

/// What the route reaches: the packages, the most bytes an upload may hold, and the number
/// the next upload's file in the incoming folder takes.
#[derive(Clone)]
struct Uploads {
    extensions: Arc<Extensions>,
    limit: u64,
    next: Arc<AtomicU64>,
}

/// The route, for the crate's set to merge: packages of at most `limit` bytes, installed in
/// `extensions`.
pub(crate) fn routes(extensions: Arc<Extensions>, limit: u64) -> Router {
    let next = Arc::new(AtomicU64::new(0));
    Router::new()
        .route(PACKAGES, post(upload))
        .with_state(Uploads {
            extensions,
            limit,
            next,
        })
}

/// `POST /extensions/packages`: the body, a package, received into the incoming folder,
/// installed for the next start, and removed from the incoming folder.
async fn upload(State(uploads): State<Uploads>, headers: HeaderMap, body: Body) -> Response {
    let installed = receive_and_install(&uploads, &headers, body).await;
    match installed {
        Ok(done) => Json(Uploaded::from(done)).into_response(),
        Err(e) => refused(e),
    }
}

/// Receives the body into a file of its own in the incoming folder, unless it says it is past
/// the limit, installs the package it holds, and removes the file, whatever came of it.
async fn receive_and_install(
    uploads: &Uploads,
    headers: &HeaderMap,
    body: Body,
) -> Result<Install> {
    let limit = uploads.limit;
    // One that says it is too large is refused before a byte of it is written.
    let declared = (headers.get(header::CONTENT_LENGTH))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > limit) {
        return Err(too_large(limit));
    }
    let incoming = uploads.extensions.incoming();
    tokio::fs::create_dir_all(&incoming)
        .await
        .map_err(|e| failed(&incoming, "made", &e))?;
    let (file, mut out) = new_file(&incoming, &uploads.next).await?;
    let received = receive(&file, &mut out, body, limit).await;
    // Once every write to it is done, the package is read through the same handle, so that
    // it is the bytes received, to their end: P2.09's reader reads it from its first byte. The
    // file is closed before it is removed.
    let source = out.into_std().await;
    let installed = match received {
        Ok(()) => {
            let extensions = uploads.extensions.clone();
            tokio::task::spawn_blocking(move || extensions.install(BufReader::new(source)))
                .await
                .unwrap_or_else(|e| Err(Error::internal(format!("the install panicked: {e}"))))
        }
        Err(e) => {
            drop(source);
            Err(e)
        }
    };
    remove(&file).await;
    match &installed {
        Ok(done) => tracing::info!(
            id = %done.id,
            version = %done.version,
            changed = done.changed,
            "a package was uploaded"
        ),
        Err(e) if e.kind() != ErrorKind::Internal => {
            tracing::info!("an uploaded package wasn't installed: {e}");
        }
        // A route's problem logs its own internal errors.
        Err(_) => {}
    }
    installed
}

/// A file of its own in `incoming`, made new, never one that is there, numbered from `next`:
/// its path, open to be written and read.
async fn new_file(incoming: &Path, next: &AtomicU64) -> Result<(PathBuf, tokio::fs::File)> {
    loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        let file = incoming.join(format!("upload-{n}.tetx"));
        let made = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&file)
            .await;
        match made {
            Ok(out) => return Ok((file, out)),
            // Left by an upload whose file couldn't be removed, or another server's on the
            // same folder: another name.
            Err(e) if e.kind() == IoKind::AlreadyExists => {}
            Err(e) => return Err(failed(&file, "made", &e)),
        }
    }
}

/// Writes `body` to `file`, through `out`, refusing it once it passes `limit` bytes.
async fn receive(file: &Path, out: &mut tokio::fs::File, body: Body, limit: u64) -> Result<()> {
    use futures_util::StreamExt;
    let mut stream = body.into_data_stream();
    let mut received = 0_u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|e| Error::invalid_argument(format!("the package's upload broke off: {e}")))?;
        received = received.saturating_add(chunk.len() as u64);
        if received > limit {
            return Err(too_large(limit));
        }
        (out.write_all(&chunk).await).map_err(|e| failed(file, "written", &e))?;
    }
    out.flush().await.map_err(|e| failed(file, "written", &e))
}

/// Removes `file`. One that can't be removed, as Windows refuses while another process
/// holds it open without sharing its deletion, is left for the next start, which empties the
/// incoming folder (P2.09); the upload's answer is its install's all the same.
async fn remove(file: &Path) {
    match tokio::fs::remove_file(file).await {
        Ok(()) => {}
        Err(e) if e.kind() == IoKind::NotFound => {}
        Err(e) => tracing::warn!(
            "{} can't be removed, and is left for the next start: {e}",
            file.display()
        ),
    }
}

/// A body past `limit` bytes, refused.
fn too_large(limit: u64) -> Error {
    Error::invalid_argument(format!(
        "the package is larger than {limit} bytes, the most an upload may hold"
    ))
}

/// What `path` couldn't be, as `e` says: the server's error.
fn failed(path: &Path, what: &str, e: &std::io::Error) -> Error {
    Error::internal(format!("{} can't be {what}: {e}", path.display()))
}

/// An upload's error as its answer: the route's problem, and, for a package a guard refused,
/// the guard's name, as `guard`.
fn refused(error: Error) -> Response {
    let Some(refusal) = Refusal::of(&error) else {
        return Problem(error).into_response();
    };
    let details = problem_details(&error);
    let status = (details.status)
        .and_then(|status| StatusCode::from_u16(status).ok())
        .unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
    let mut body = serde_json::to_value(&details).unwrap_or_default();
    if let Some(fields) = body.as_object_mut() {
        fields.insert("guard".to_owned(), refusal.guard.name().into());
    }
    let mut answer = (status, body.to_string()).into_response();
    (answer.headers_mut()).insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    answer
}
