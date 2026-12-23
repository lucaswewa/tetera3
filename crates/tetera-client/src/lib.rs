//! A Rust client of Tetera's server (P1.16): its Things' properties and actions, their
//! observation over server-sent events, and the MJPEG and WebSocket streams, for examples,
//! tools and tests.
//!
//! It speaks the API as the app's client does (ADR-0022), under ADR-0021's conventions:
//!
//! - A [`Client`] is the server's origin, as `http://127.0.0.1:5000`. Its root is the API's,
//!   `/api/v1/` there, and every path is resolved against it.
//! - A [`Thing`] is a Thing's description and the client. Every URL it uses comes from the
//!   description's forms and links, on the client's origin: never from the description's
//!   `base`, or an invocation's `href`, which teta-wot writes from the request's `Host`.
//! - An [`Invocation`] is an action's, followed until it ends: first after 50 ms, each wait
//!   half as long again, up to 1 s. A poll that has no answer, or one of 5xx, is tried again
//!   at the next wait; one of 4xx ends it.
//! - Every call has a time limit, [`TIME_LIMIT`] unless the client is built with another.
//!   On a stream it holds until the answer's headers, not for the stream.
//! - Every failure is an [`Error`]: no answer, the time limit, or an answer that isn't a
//!   success, in the server's words, with ADR-0021's kind of error when it said one.
//!
//! The streams: a property's values or an event's data over server-sent events
//! ([`sse::Values`]), all of a Thing's ([`sse::Named`]); an MJPEG stream's frames
//! ([`mjpeg::Frames`]); a binary stream's messages ([`socket::BinaryStream`]); and the Thing's
//! own WebSocket ([`socket::ThingSocket`]).
//!
//! ```no_run
//! # async fn moves() -> tetera_client::Result<()> {
//! use serde_json::{Value, json};
//! use tetera_client::Client;
//!
//! let client = Client::new("http://127.0.0.1:5000")?;
//! let stage = client.thing("stage").await?;
//! let mut positions = stage.observe::<Value>("position").await?;
//! let mut invocation = stage.invoke("move_absolute", json!({"x": 100.0})).await?;
//! invocation.output::<Value>().await?;
//! let there = positions.until(|p| p["x"] == 100.0).await?;
//! println!("at {there}");
//! # Ok(())
//! # }
//! ```
//!
//! The test kit, `tetera-testkit`, starts servers for tests and hands each a client.

mod client;
pub mod error;
pub mod invocation;
pub mod mjpeg;
pub mod socket;
pub mod sse;
pub mod td;
mod thing;

pub use client::{Answer, Body, Builder, Client};
pub use error::{Error, Kind, Result};
pub use hyper::Method;
pub use invocation::{Invocation, Record, Status};
pub use td::ThingDescription;
pub use thing::Thing;

use std::time::Duration;

/// The API's prefix on the server: every Thing is under it (ADR-0021).
pub const API_PREFIX: &str = "/api/v1";

/// How long a call waits for its answer, unless the client is built with another limit; on a
/// stream, for the answer's headers.
pub const TIME_LIMIT: Duration = Duration::from_secs(10);
