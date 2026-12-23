//! WebSockets: a Thing's own, at `{thing}/ws`, and its binary streams.
//!
//! On a Thing's socket the client asks with `addPropertyObservation`,
//! `addActionObservation` or `addEventSubscription`, each naming its affordances in `data`.
//! The server answers only what it refuses, a `response` with an `error`, and otherwise sends
//! `propertyStatus`, `actionStatus` and `event` messages as they happen.
//!
//! A binary stream's socket takes its parameters as JSON text, and answers the ones it
//! refuses with `{"error": "invalid parameters: …"}`; its messages are binary. A slow client
//! misses messages rather than holding the stream up.

use crate::client::{Client, chain, to_json};
use crate::error::{self, Error, Kind, Result};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// The name the client observes to learn that the server has taken what it sent before:
/// no affordance can have it, so the server refuses it.
const SETTLED: &str = "\u{0}tetera-client: settled?";

/// A message received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    /// Text, as JSON is sent.
    Text(String),
    /// Bytes.
    Binary(Bytes),
}

/// A WebSocket, open.
#[derive(Debug)]
pub struct Socket {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    call: String,
}

impl Socket {
    /// Opens a WebSocket to `reference`, on the client's origin, within its time limit.
    pub(crate) async fn open(client: &Client, reference: &str) -> Result<Self> {
        let url = client.ws_url(reference);
        let call = format!("GET {} (a WebSocket)", client.path(reference));
        let connect = async {
            match tokio_tungstenite::connect_async(url.as_str()).await {
                Ok((stream, _)) => Ok(stream),
                Err(tungstenite::Error::Http(answer)) => {
                    let body = answer.body().as_deref().unwrap_or_default();
                    Err(error::answered(answer.status().as_u16(), body))
                }
                Err(e) => Err(Error::network(chain(&e))),
            }
        };
        let stream = client.within(connect).await.map_err(|e| e.of_call(&call))?;
        Ok(Self { stream, call })
    }

    /// The call that opened it, as `GET /api/v1/stage/ws (a WebSocket)`.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// Sends `text`.
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<()> {
        let sent = self.stream.send(Message::text(text.into())).await;
        sent.map_err(|e| Error::network(chain(&e)).of_call(&self.call))
    }

    /// Sends `value` as JSON text.
    pub async fn send_json(&mut self, value: impl Serialize) -> Result<()> {
        let text = to_json(value)?.to_string();
        self.send_text(text).await
    }

    /// The next message, text or binary, or `None` once the socket has closed. Pings are
    /// answered as they come, and skipped.
    pub async fn next(&mut self) -> Result<Option<Received>> {
        loop {
            match self.stream.next().await {
                None | Some(Ok(Message::Close(_))) => return Ok(None),
                Some(Ok(Message::Text(text))) => return Ok(Some(Received::Text(text.to_string()))),
                Some(Ok(Message::Binary(bytes))) => return Ok(Some(Received::Binary(bytes))),
                Some(Ok(_)) => {}
                Some(Err(
                    tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed,
                )) => {
                    return Ok(None);
                }
                Some(Err(e)) => {
                    let error = Error::network(format!("the socket broke off: {}", chain(&e)));
                    return Err(error.of_call(&self.call));
                }
            }
        }
    }

    /// Closes it, as a client does.
    pub async fn close(mut self) -> Result<()> {
        match self.stream.close(None).await {
            Ok(())
            | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                Ok(())
            }
            Err(e) => Err(Error::network(chain(&e)).of_call(&self.call)),
        }
    }
}

/// What a Thing's socket says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Notification {
    /// A property's new value.
    Property {
        /// The property's name.
        name: String,
        /// Its value.
        value: Value,
    },
    /// An action's invocation, as it changed.
    Action {
        /// The action's name.
        name: String,
        /// What the server said of it.
        status: Value,
    },
    /// An event.
    Event {
        /// The event's name.
        name: String,
        /// Its data.
        data: Value,
        /// When it happened, as the server wrote it.
        timestamp: Option<String>,
    },
    /// An observation or subscription the server refused: of what isn't there (`404`), or a
    /// property that isn't observable (`403`). The rest of the names it was sent with were
    /// skipped.
    Refused {
        /// What was asked, as `observeproperty`.
        operation: String,
        /// The name refused.
        name: String,
        /// Its status, as `404`.
        status: String,
        /// Why, in the server's words.
        detail: String,
    },
    /// A message of another kind, as it came.
    Other(Value),
}

/// A Thing's own WebSocket: its properties, actions and events, as they change.
#[derive(Debug)]
pub struct ThingSocket {
    socket: Socket,
    ready: VecDeque<Notification>,
}

impl ThingSocket {
    pub(crate) fn new(socket: Socket) -> Self {
        Self {
            socket,
            ready: VecDeque::new(),
        }
    }

    /// Observes the property `property`: each change of its value is sent.
    pub async fn observe(&mut self, property: &str) -> Result<()> {
        self.ask("addPropertyObservation", property).await
    }

    /// Observes the action `action`: each change of its invocations is sent.
    pub async fn observe_action(&mut self, action: &str) -> Result<()> {
        self.ask("addActionObservation", action).await
    }

    /// Subscribes to the event `event`: each time it happens is sent.
    pub async fn subscribe(&mut self, event: &str) -> Result<()> {
        self.ask("addEventSubscription", event).await
    }

    /// Waits until the server has taken all that was asked before: it is sent a name no
    /// affordance has, which the server refuses in its turn. Notifications that come
    /// meanwhile are kept for [`next`](Self::next).
    pub async fn settled(&mut self) -> Result<()> {
        self.ask("addEventSubscription", SETTLED).await?;
        let mut kept = VecDeque::new();
        loop {
            match self.receive().await? {
                Some(Notification::Refused { name, .. }) if name == SETTLED => break,
                Some(notification) => kept.push_back(notification),
                None => {
                    let error = Error::network("the socket closed before the server answered");
                    return Err(error.of_call(self.socket.call()));
                }
            }
        }
        kept.extend(self.ready.drain(..));
        self.ready = kept;
        Ok(())
    }

    /// The next notification, or `None` once the socket has closed.
    pub async fn next(&mut self) -> Result<Option<Notification>> {
        if let Some(notification) = self.ready.pop_front() {
            return Ok(Some(notification));
        }
        self.receive().await
    }

    /// The first notification that passes `check`; the socket's closing first is an error.
    pub async fn until(
        &mut self,
        mut check: impl FnMut(&Notification) -> bool,
    ) -> Result<Notification> {
        loop {
            match self.next().await? {
                Some(notification) if check(&notification) => return Ok(notification),
                Some(_) => {}
                None => {
                    let error = Error::network("the socket closed before what was waited for came");
                    return Err(error.of_call(self.socket.call()));
                }
            }
        }
    }

    /// Closes it.
    pub async fn close(self) -> Result<()> {
        self.socket.close().await
    }

    async fn ask(&mut self, message_type: &str, name: &str) -> Result<()> {
        let mut data = Map::new();
        data.insert(name.to_owned(), Value::Bool(true));
        let message = json!({"messageType": message_type, "data": data});
        self.socket.send_json(message).await
    }

    /// The next notification from the server, past what is kept.
    async fn receive(&mut self) -> Result<Option<Notification>> {
        loop {
            if let Some(notification) = self.ready.pop_front() {
                return Ok(Some(notification));
            }
            match self.socket.next().await? {
                None => return Ok(None),
                Some(Received::Binary(_)) => {}
                Some(Received::Text(text)) => match serde_json::from_str::<Value>(&text) {
                    Ok(message) => self.ready.extend(notifications(message)),
                    Err(e) => {
                        let error = Error::malformed(format!("{e}, in `{text}`"));
                        return Err(error.of_call(self.socket.call()));
                    }
                },
            }
        }
    }
}

/// What one message from a Thing's socket says.
fn notifications(message: Value) -> Vec<Notification> {
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let data = message.get("data").and_then(Value::as_object);
    match message.get("messageType").and_then(Value::as_str) {
        Some("propertyStatus") if data.is_some() => (data.into_iter().flatten())
            .map(|(name, value)| Notification::Property {
                name: name.clone(),
                value: value.clone(),
            })
            .collect(),
        Some("actionStatus") if data.is_some() => {
            let data = &message["data"];
            vec![Notification::Action {
                name: text(data, "action name"),
                status: data.get("status").cloned().unwrap_or(Value::Null),
            }]
        }
        Some("event") if data.is_some() => (data.into_iter().flatten())
            .map(|(name, happened)| Notification::Event {
                name: name.clone(),
                data: happened.get("data").cloned().unwrap_or(Value::Null),
                timestamp: happened
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect(),
        Some("response") if message.get("error").is_some() => {
            let error = &message["error"];
            vec![Notification::Refused {
                operation: text(&message, "operation"),
                name: text(&message, "name"),
                status: text(error, "status"),
                detail: text(error, "detail"),
            }]
        }
        _ => vec![Notification::Other(message)],
    }
}

/// A binary stream: its messages, and the parameters it takes.
#[derive(Debug)]
pub struct BinaryStream {
    socket: Socket,
}

impl BinaryStream {
    /// Opens the stream at `reference`, sending it `params` first, if given.
    pub(crate) async fn open(
        client: &Client,
        reference: &str,
        params: Option<Value>,
    ) -> Result<Self> {
        let mut stream = Self {
            socket: Socket::open(client, reference).await?,
        };
        if let Some(params) = params {
            stream.set(params).await?;
        }
        Ok(stream)
    }

    /// Sends the stream new parameters. The server says nothing of those it takes; it
    /// answers those it refuses, which [`next`](Self::next) gives as an error.
    pub async fn set(&mut self, params: impl Serialize) -> Result<()> {
        self.socket.send_json(params).await
    }

    /// The next message, or `None` once the stream has closed. A refusal of the parameters
    /// is an error, [`Kind::Refused`]; the stream stays open with those it had.
    pub async fn next(&mut self) -> Result<Option<Bytes>> {
        match self.socket.next().await? {
            None => Ok(None),
            Some(Received::Binary(bytes)) => Ok(Some(bytes)),
            Some(Received::Text(text)) => {
                let said: Option<Value> = serde_json::from_str(&text).ok();
                let error = said
                    .as_ref()
                    .and_then(|s| s.get("error"))
                    .and_then(Value::as_str);
                let error = match error {
                    Some(said) => Error::new(Kind::Refused, said),
                    None => Error::malformed(format!("a message of text, `{text}`")),
                };
                Err(error.of_call(self.socket.call()))
            }
        }
    }

    /// Closes it.
    pub async fn close(self) -> Result<()> {
        self.socket.close().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_message_of_a_thing_s_socket_is_read_as_teta_wot_writes_it() {
        let property = json!({"messageType": "propertyStatus", "data": {"a": 1, "b": [2]}});
        assert_eq!(
            notifications(property),
            [
                Notification::Property {
                    name: "a".into(),
                    value: json!(1)
                },
                Notification::Property {
                    name: "b".into(),
                    value: json!([2])
                },
            ]
        );
        let action = json!({"messageType": "actionStatus", "data": {"action name": "home", "status": "running"}});
        assert_eq!(
            notifications(action),
            [Notification::Action {
                name: "home".into(),
                status: json!("running")
            }]
        );
        let event = json!({"messageType": "event", "data": {"arrived": {"data": {"x": 1}, "timestamp": "2026-12-23T19:00:00.000001Z"}}});
        assert_eq!(
            notifications(event),
            [Notification::Event {
                name: "arrived".into(),
                data: json!({"x": 1}),
                timestamp: Some("2026-12-23T19:00:00.000001Z".into()),
            }]
        );
        let refused = json!({"messageType": "response", "operation": "observeproperty", "name": "x", "error": {"status": "403", "type": "…#not-observable", "title": "Not Observable", "detail": "Property 'x' is not observable."}});
        assert_eq!(
            notifications(refused),
            [Notification::Refused {
                operation: "observeproperty".into(),
                name: "x".into(),
                status: "403".into(),
                detail: "Property 'x' is not observable.".into(),
            }]
        );
        let other = json!({"messageType": "propertyStatus", "data": 3});
        assert_eq!(notifications(other.clone()), [Notification::Other(other)]);
    }
}
