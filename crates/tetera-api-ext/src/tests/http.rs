//! A package's bytes `POST`ed to the upload's route, as the app's upload would: the client
//! speaks JSON, so this is hyper's own, as `tetera-api-sim`'s kit tests' `put` is. Shared by
//! the unit tests and the kit's (`tests/kit.rs`), so it names no item of the crate's.

use bytes::Bytes;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::Frame;
use hyper_util::client::legacy::Client as HttpClient;
use hyper_util::rt::TokioExecutor;
use serde_json::Value;
use std::convert::Infallible;

/// What answered an upload: its status, its media type, and its body, as JSON if it is.
#[derive(Debug)]
pub struct Answered {
    /// Its status.
    pub status: u16,
    /// Its `content-type`.
    pub media_type: String,
    /// Its body, as JSON: null if it isn't.
    pub json: Value,
}

/// How the bytes are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// In one piece, its length said.
    Whole,
    /// In pieces of `n` bytes, chunked, its length unsaid.
    Chunked(usize),
}

/// `POST`s `bytes` to `url`, as `sent`, with the bearer token `token` if given.
pub async fn post(url: &str, bytes: Vec<u8>, sent: Sent, token: Option<&str>) -> Answered {
    let mut request = hyper::Request::post(url).header("content-type", "application/octet-stream");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let answer = match sent {
        Sent::Whole => {
            let client = HttpClient::builder(TokioExecutor::new()).build_http();
            let request = request.body(Full::new(Bytes::from(bytes))).unwrap();
            client.request(request).await.unwrap()
        }
        Sent::Chunked(n) => {
            let chunks: Vec<_> = (bytes.chunks(n.max(1)))
                .map(|chunk| Ok::<_, Infallible>(Frame::data(Bytes::copy_from_slice(chunk))))
                .collect();
            let body = StreamBody::new(futures_util::stream::iter(chunks));
            let client = HttpClient::builder(TokioExecutor::new()).build_http();
            client.request(request.body(body).unwrap()).await.unwrap()
        }
    };
    let status = answer.status().as_u16();
    let media_type = (answer.headers().get("content-type"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Answered {
        status,
        media_type,
        json,
    }
}
