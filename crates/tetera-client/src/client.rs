//! The client and its transport: HTTP/1.1 over hyper, one pool of connections per client.

use crate::error::{self, Error, Kind, Result};
use crate::invocation::{Invocation, Record};
use crate::socket::Socket;
use crate::sse::EventStream;
use crate::td::{self, ThingDescription};
use crate::{API_PREFIX, TIME_LIMIT, Thing};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{ACCEPT, CONTENT_TYPE, HeaderMap};
use hyper::{Method, Request, Response};
use hyper_util::client::legacy::Client as Pool;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// A client of one server: cheap to clone, its clones sharing their connections.
///
/// Its calls take a path as the API's forms give them: one from the origin, as
/// `/api/v1/stage/position`; one from the API's root, as `stage/position`; or a URL, of
/// which only the path is used, on the client's own origin.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    pool: Pool<HttpConnector, Full<Bytes>>,
    /// The server's host and port, as `127.0.0.1:5000`.
    authority: String,
    /// The API's root on the server: `/api/v1/`.
    root: String,
    /// How long a call waits for its answer.
    limit: Duration,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("root", &self.root())
            .field("time_limit", &self.inner.limit)
            .finish_non_exhaustive()
    }
}

/// How to make a [`Client`] other than with its defaults.
#[derive(Debug, Clone)]
pub struct Builder {
    origin: String,
    prefix: String,
    limit: Duration,
}

impl Builder {
    /// The API's prefix, if not [`API_PREFIX`]: `/` for a server of Things at its root.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// How long a call waits for its answer, if not [`TIME_LIMIT`].
    pub fn time_limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }

    /// The client. Refuses an origin that isn't `http://host:port`, without a path.
    pub fn build(self) -> Result<Client> {
        let authority = authority_of(&self.origin)?;
        let prefix = self.prefix.trim_matches('/');
        let root = match prefix {
            "" => "/".to_owned(),
            prefix => format!("/{prefix}/"),
        };
        let mut connector = HttpConnector::new();
        // Small calls, answered at once: polls wait for no acknowledgement.
        connector.set_nodelay(true);
        let pool = Pool::builder(TokioExecutor::new()).build(connector);
        let inner = Inner {
            pool,
            authority,
            root,
            limit: self.limit,
        };
        Ok(Client {
            inner: Arc::new(inner),
        })
    }
}

impl Client {
    /// A client of the server at `origin`, as `http://127.0.0.1:5000`.
    pub fn new(origin: &str) -> Result<Self> {
        Self::builder(origin).build()
    }

    /// A client of the server listening at `address`.
    pub fn at(address: SocketAddr) -> Self {
        let made = Self::new(&format!("http://{address}"));
        made.expect("an address is an origin")
    }

    /// A client of the server at `origin`, to make other than with the defaults.
    pub fn builder(origin: &str) -> Builder {
        Builder {
            origin: origin.to_owned(),
            prefix: API_PREFIX.to_owned(),
            limit: TIME_LIMIT,
        }
    }

    /// The server's origin: `http://127.0.0.1:5000`.
    pub fn origin(&self) -> String {
        format!("http://{}", self.inner.authority)
    }

    /// The API's root: `http://127.0.0.1:5000/api/v1/`.
    pub fn root(&self) -> String {
        self.url("")
    }

    /// How long a call waits for its answer.
    pub fn time_limit(&self) -> Duration {
        self.inner.limit
    }

    /// The path, on the server, of `reference`: from the origin, from the API's root, or a
    /// URL's (above).
    pub fn path(&self, reference: &str) -> String {
        if let Some((_, rest)) = reference.split_once("://") {
            return rest
                .find('/')
                .map_or_else(|| "/".to_owned(), |at| rest[at..].to_owned());
        }
        if reference.starts_with('/') {
            return reference.to_owned();
        }
        format!("{}{reference}", self.inner.root)
    }

    /// The URL of `reference`, on the client's origin.
    pub fn url(&self, reference: &str) -> String {
        format!("http://{}{}", self.inner.authority, self.path(reference))
    }

    /// The WebSocket's URL of `reference`, on the client's origin.
    pub fn ws_url(&self, reference: &str) -> String {
        format!("ws://{}{}", self.inner.authority, self.path(reference))
    }

    /// Calls `reference` with `method`, and `body` as JSON if given: the answer, if it is a
    /// success.
    pub async fn request(
        &self,
        method: Method,
        reference: &str,
        body: Option<&Value>,
    ) -> Result<Answer> {
        let path = self.path(reference);
        let call = format!("{method} {path}");
        let body = body.map(|value| Bytes::from(value.to_string()));
        let exchange = async {
            let response = self.send(method, &path, "application/json", body).await?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = collect(response).await?;
            Ok(Answer {
                status,
                headers,
                body,
                call: call.clone(),
            })
        };
        let answer = self.within(exchange).await.map_err(|e| e.of_call(&call))?;
        if !(200..300).contains(&answer.status) {
            return Err(error::answered(answer.status, &answer.body).of_call(call));
        }
        Ok(answer)
    }

    /// `GET`s `reference`.
    pub async fn get(&self, reference: &str) -> Result<Answer> {
        self.request(Method::GET, reference, None).await
    }

    /// `GET`s `reference`, its answer read as JSON.
    pub async fn get_json<T: DeserializeOwned>(&self, reference: &str) -> Result<T> {
        self.get(reference).await?.json()
    }

    /// `PUT`s `value` at `reference`, as JSON.
    pub async fn put_json(&self, reference: &str, value: impl Serialize) -> Result<Answer> {
        let body = to_json(value)?;
        self.request(Method::PUT, reference, Some(&body)).await
    }

    /// `POST`s `value` to `reference`, as JSON.
    pub async fn post_json(&self, reference: &str, value: impl Serialize) -> Result<Answer> {
        let body = to_json(value)?;
        self.request(Method::POST, reference, Some(&body)).await
    }

    /// `DELETE`s `reference`.
    pub async fn delete(&self, reference: &str) -> Result<Answer> {
        self.request(Method::DELETE, reference, None).await
    }

    /// `GET`s `reference`, accepting `accept`, and gives its body as it comes, once its
    /// headers say it is a success. The time limit holds until the headers only.
    pub async fn stream(&self, reference: &str, accept: &str) -> Result<Body> {
        let path = self.path(reference);
        let call = format!("GET {path}");
        let send = self.send(Method::GET, &path, accept, None);
        let response = self.within(send).await.map_err(|e| e.of_call(&call))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let body = self.within(collect(response)).await;
            let body = body.map_err(|e| e.of_call(&call))?;
            return Err(error::answered(status, &body).of_call(call));
        }
        let content_type = (response.headers().get(CONTENT_TYPE))
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Ok(Body {
            incoming: response.into_body(),
            content_type,
            call,
        })
    }

    /// The server-sent events at `reference`.
    pub async fn events(&self, reference: &str) -> Result<EventStream> {
        let body = self.stream(reference, "text/event-stream").await?;
        Ok(EventStream::new(body))
    }

    /// A WebSocket to `reference`, opened within the time limit.
    pub async fn socket(&self, reference: &str) -> Result<Socket> {
        Socket::open(self, reference).await
    }

    /// The server's Things, each with its description's URL, as the server writes it.
    pub async fn things(&self) -> Result<BTreeMap<String, String>> {
        self.get_json("things/").await
    }

    /// Every Thing's description, by name.
    pub async fn descriptions(&self) -> Result<BTreeMap<String, ThingDescription>> {
        self.get_json("thing_descriptions/").await
    }

    /// The description of the Thing named `thing`.
    pub async fn description(&self, thing: &str) -> Result<ThingDescription> {
        self.get_json(&format!("{}/", td::encode(thing))).await
    }

    /// The Thing named `thing`, its description read.
    pub async fn thing(&self, thing: &str) -> Result<Thing> {
        let description = self.description(thing).await?;
        Ok(Thing::new(self.clone(), thing, description))
    }

    /// The invocations the server keeps, of every action, as lists show them.
    pub async fn invocations(&self) -> Result<Vec<Record>> {
        self.get_json("action_invocations").await
    }

    /// The invocation `id`, as it is now.
    pub async fn invocation(&self, id: Uuid) -> Result<Invocation> {
        let at = format!("action_invocations/{id}");
        let record = self.get_json(&at).await?;
        Ok(Invocation::new(self.clone(), record, at.clone(), at))
    }

    /// `run`, or the time limit's error if it doesn't end within it.
    pub(crate) async fn within<T>(&self, run: impl Future<Output = Result<T>>) -> Result<T> {
        let limit = self.inner.limit;
        match tokio::time::timeout(limit, run).await {
            Ok(done) => done,
            Err(_) => Err(Error::timeout(limit)),
        }
    }

    /// Sends one request, accepting `accept`: the answer's headers.
    async fn send(
        &self,
        method: Method,
        path: &str,
        accept: &str,
        body: Option<Bytes>,
    ) -> Result<Response<Incoming>> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("http://{}{path}", self.inner.authority))
            .header(ACCEPT, accept);
        if body.is_some() {
            request = request.header(CONTENT_TYPE, "application/json");
        }
        let request = request.body(Full::new(body.unwrap_or_default()));
        let request = request.map_err(|e| Error::new(Kind::Invalid, format!("no request: {e}")))?;
        let answer = self.inner.pool.request(request).await;
        answer.map_err(|e| Error::network(chain(&e)))
    }
}

/// An answer that was a success.
#[derive(Debug, Clone)]
pub struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Bytes,
    call: String,
}

impl Answer {
    /// Its status: 200, 201 or 204.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Its header `name`, if it has it, and it is text.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// Its body.
    pub fn bytes(&self) -> &Bytes {
        &self.body
    }

    /// Its body, as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Its body, read as JSON into `T`. One that won't do is the server's error.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|e| {
            let said = String::from_utf8_lossy(&self.body);
            let said: String = said.chars().take(200).collect();
            Error::malformed(format!("{e}, in `{said}`")).of_call(&self.call)
        })
    }
}

/// The body of an answer, as it comes: a stream's.
#[derive(Debug)]
pub struct Body {
    incoming: Incoming,
    content_type: Option<String>,
    call: String,
}

impl Body {
    /// The answer's `Content-Type`.
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// The call that answered it, as `GET /api/v1/stage/position`.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// The next part of it as it came, or `None` once it has ended.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        loop {
            match self.incoming.frame().await {
                None => return Ok(None),
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) if !data.is_empty() => return Ok(Some(data)),
                    // Trailers, or nothing.
                    _ => {}
                },
                Some(Err(e)) => {
                    let error = Error::network(format!("the stream broke off: {}", chain(&e)));
                    return Err(error.of_call(&self.call));
                }
            }
        }
    }
}

/// The host and port of `origin`, `http://host:port` with no path but `/`.
fn authority_of(origin: &str) -> Result<String> {
    let refused = |why: &str| {
        let message =
            format!("`{origin}` isn't a server's origin, as `http://127.0.0.1:5000`: {why}");
        Error::new(Kind::Invalid, message)
    };
    let Some((scheme, rest)) = origin.split_once("://") else {
        return Err(refused("it has no scheme"));
    };
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(refused("only `http` is spoken"));
    }
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if authority.is_empty() {
        return Err(refused("it has no host"));
    }
    if !(path.is_empty() || path == "/") {
        return Err(refused("it has a path"));
    }
    if authority.contains(['@', '?', '#', ' ']) {
        return Err(refused("it has more than a host and a port"));
    }
    Ok(authority.to_owned())
}

/// The body of `response`, all of it.
async fn collect(response: Response<Incoming>) -> Result<Bytes> {
    match response.into_body().collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(e) => Err(Error::network(format!(
            "the answer broke off: {}",
            chain(&e)
        ))),
    }
}

/// `value` as JSON; one that can't be is refused before anything is sent.
pub(crate) fn to_json(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| Error::new(Kind::Invalid, format!("not JSON: {e}")))
}

/// `error` and each of its causes, as `client error (Connect): tcp connect error: …`.
pub(crate) fn chain(error: &dyn std::error::Error) -> String {
    let mut said = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let more = next.to_string();
        if !said.ends_with(&more) {
            said.push_str(": ");
            said.push_str(&more);
        }
        cause = next.source();
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_a_scheme_a_host_and_a_port() {
        let client = Client::new("http://127.0.0.1:5000/").unwrap();
        assert_eq!(client.origin(), "http://127.0.0.1:5000");
        assert_eq!(client.root(), "http://127.0.0.1:5000/api/v1/");
        assert_eq!(
            Client::new("HTTP://[::1]:5000").unwrap().origin(),
            "http://[::1]:5000"
        );
        for refused in [
            "127.0.0.1:5000",
            "https://127.0.0.1:5000",
            "http://",
            "http://127.0.0.1:5000/api/v1",
            "http://user@127.0.0.1:5000",
        ] {
            let error = Client::new(refused).unwrap_err();
            assert_eq!(error.kind(), Kind::Invalid, "{refused}");
            assert!(error.message().contains(refused), "{error}");
        }
    }

    #[test]
    fn paths_are_resolved_against_the_api_s_root_on_the_client_s_origin() {
        let client = Client::at("127.0.0.1:5000".parse().unwrap());
        assert_eq!(client.path("stage/position"), "/api/v1/stage/position");
        assert_eq!(
            client.path("/api/v1/stage/position"),
            "/api/v1/stage/position"
        );
        // A URL's host is never followed: teta-wot writes it from the request's `Host`.
        assert_eq!(
            client.path("http://elsewhere:80/api/v1/x?y=1"),
            "/api/v1/x?y=1"
        );
        assert_eq!(client.path("ws://elsewhere"), "/");
        assert_eq!(
            client.ws_url("stage/ws"),
            "ws://127.0.0.1:5000/api/v1/stage/ws"
        );
        let bare = Client::builder("http://h:1").prefix("/").build().unwrap();
        assert_eq!(bare.url("stage/"), "http://h:1/stage/");
        assert_eq!(
            Client::builder("http://h:1")
                .prefix("v2/")
                .build()
                .unwrap()
                .root(),
            "http://h:1/v2/"
        );
    }

    #[test]
    fn an_error_s_causes_are_said_once_each() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused");
        let outer = Error::new(Kind::Network, "no answer").with_source(io);
        assert_eq!(chain(&outer), "no answer: refused");
    }
}
