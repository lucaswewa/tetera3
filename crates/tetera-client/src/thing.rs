//! A Thing: its description, and the calls its forms and links describe.

use crate::client::to_json;
use crate::error::{Error, Result};
use crate::invocation::{Invocation, Record};
use crate::mjpeg::Frames;
use crate::socket::{BinaryStream, ThingSocket};
use crate::sse::{Named, Values};
use crate::td::{self, Affordance, Form, ThingDescription};
use crate::{Client, Method};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::fmt;
use std::sync::Arc;

/// A Thing on the server, as its description has it. Every call it makes is at a form's or a
/// link's path, on the client's origin; what the description lacks is an error of
/// [`Absent`](crate::Kind::Absent), and nothing is sent.
#[derive(Clone)]
pub struct Thing {
    client: Client,
    name: String,
    description: Arc<ThingDescription>,
}

impl fmt::Debug for Thing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Thing")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Which of a Thing's affordances.
#[derive(Clone, Copy)]
enum Of {
    Property,
    Action,
    Event,
}

impl Thing {
    pub(crate) fn new(client: Client, name: &str, description: ThingDescription) -> Self {
        Self {
            client,
            name: name.to_owned(),
            description: Arc::new(description),
        }
    }

    /// Its name on the server, as `stage`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its description, as it was read.
    pub fn description(&self) -> &ThingDescription {
        &self.description
    }

    /// The client it calls through.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Reads the property `property`.
    pub async fn read<T: DeserializeOwned>(&self, property: &str) -> Result<T> {
        let form = self.form(Of::Property, property, "readproperty", false)?;
        self.client.get_json(&form.href).await
    }

    /// Writes `value` to the property `property`.
    pub async fn write(&self, property: &str, value: impl Serialize) -> Result<()> {
        let form = self.form(Of::Property, property, "writeproperty", false)?;
        self.client.put_json(&form.href, value).await.map(drop)
    }

    /// Resets the property `property` to its default, as teta-wot does a resettable one's at
    /// its path's `reset`.
    pub async fn reset(&self, property: &str) -> Result<()> {
        let form = self.form(Of::Property, property, "readproperty", false)?;
        let path = format!("{}/reset", self.client.path(&form.href));
        self.client
            .request(Method::POST, &path, None)
            .await
            .map(drop)
    }

    /// Reads all its properties, by name.
    pub async fn read_all(&self) -> Result<Map<String, Value>> {
        let form = self.own_form("readallproperties", false)?;
        self.client.get_json(&form.href).await
    }

    /// Writes several of its properties at once: `values` by name.
    pub async fn write_many(&self, values: impl Serialize) -> Result<()> {
        let form = self.own_form("writemultipleproperties", false)?;
        self.client.put_json(&form.href, values).await.map(drop)
    }

    /// Observes the property `property` over server-sent events: each of its values, as it
    /// changes.
    pub async fn observe<T: DeserializeOwned>(&self, property: &str) -> Result<Values<T>> {
        let form = self.form(Of::Property, property, "observeproperty", true)?;
        Ok(Values::new(self.client.events(&form.href).await?))
    }

    /// Observes all its observable properties over server-sent events, each value named by
    /// its property.
    pub async fn observe_all(&self) -> Result<Named> {
        let form = self.own_form("observeallproperties", true)?;
        Ok(Named::new(self.client.events(&form.href).await?))
    }

    /// Invokes the action `action` with `input`, `()` for none: its invocation, started.
    pub async fn invoke(&self, action: &str, input: impl Serialize) -> Result<Invocation> {
        let affordance = self.affordance(Of::Action, action)?;
        let form = self.form(Of::Action, action, "invokeaction", false)?;
        let input = match to_json(input)? {
            // teta-wot takes a missing input as none; an object's fields may all have defaults.
            Value::Null if affordance.takes_an_object() => Some(Value::Object(Map::new())),
            Value::Null => None,
            input => Some(input),
        };
        let answer = (self.client)
            .request(Method::POST, &form.href, input.as_ref())
            .await?;
        let record: Record = answer.json()?;
        let id = record.id.to_string();
        let at = |op: &str| {
            let form = td::find(&affordance.forms, op, false);
            let href = form.map(|form| form.expand(&[("id", &id)]));
            href.unwrap_or_else(|| format!("action_invocations/{id}"))
        };
        let (query, cancel) = (at("queryaction"), at("cancelaction"));
        Ok(Invocation::new(self.client.clone(), record, query, cancel))
    }

    /// Invokes the action `action` with `input`, `()` for none, and follows it until it
    /// ends: its output, if it completed ([`Invocation::output`]).
    pub async fn run<T: DeserializeOwned>(&self, action: &str, input: impl Serialize) -> Result<T> {
        self.invoke(action, input).await?.output().await
    }

    /// The invocations of the action `action` the server keeps, as lists show them.
    pub async fn invocations(&self, action: &str) -> Result<Vec<Record>> {
        let form = self.form(Of::Action, action, "invokeaction", false)?;
        self.client.get_json(&form.href).await
    }

    /// Subscribes to the event `event` over server-sent events: its data, each time it
    /// happens.
    pub async fn subscribe<T: DeserializeOwned>(&self, event: &str) -> Result<Values<T>> {
        let form = self.form(Of::Event, event, "subscribeevent", true)?;
        Ok(Values::new(self.client.events(&form.href).await?))
    }

    /// Subscribes to all its events over server-sent events, each one's data named by its
    /// event.
    pub async fn subscribe_all(&self) -> Result<Named> {
        let form = self.own_form("subscribeallevents", true)?;
        Ok(Named::new(self.client.events(&form.href).await?))
    }

    /// The frames of its MJPEG stream `stream`, the last part of the stream's link.
    pub async fn mjpeg(&self, stream: &str) -> Result<Frames> {
        let link = self.description.link(td::MJPEG, stream);
        let Some(link) = link else {
            return Err(self.absent(format_args!("MJPEG stream `{stream}`")));
        };
        Frames::new(self.client.stream(&link.href, td::MJPEG).await?)
    }

    /// Opens its binary stream `stream`, the last part of the stream's link, sending it
    /// `params` first, if given.
    pub async fn binary(&self, stream: &str, params: Option<Value>) -> Result<BinaryStream> {
        let link = self.description.link(td::BINARY, stream);
        let link = link.filter(|link| link.subprotocol.as_deref() == Some("websocket"));
        let Some(link) = link else {
            return Err(self.absent(format_args!("binary stream `{stream}`")));
        };
        BinaryStream::open(&self.client, &link.href, params).await
    }

    /// Opens its own WebSocket, at the URL its forms give it, else at `{thing}/ws`, where
    /// teta-wot serves every Thing's.
    pub async fn socket(&self) -> Result<ThingSocket> {
        let description = &self.description;
        let affordances = (description.properties.values()).chain(description.events.values());
        let form = affordances.flat_map(|a| &a.forms).find(|form| {
            let scheme = form.href.split_once("://").map(|(scheme, _)| scheme);
            matches!(scheme, Some("ws" | "wss"))
        });
        let reference = form.map_or_else(
            || format!("{}/ws", td::encode(&self.name)),
            |form| form.href.clone(),
        );
        Ok(ThingSocket::new(self.client.socket(&reference).await?))
    }

    /// The affordance `name`, of the kind `of`.
    fn affordance(&self, of: Of, name: &str) -> Result<&Affordance> {
        let (all, noun) = match of {
            Of::Property => (&self.description.properties, "property"),
            Of::Action => (&self.description.actions, "action"),
            Of::Event => (&self.description.events, "event"),
        };
        all.get(name)
            .ok_or_else(|| self.absent(format_args!("{noun} `{name}`")))
    }

    /// The form that performs `op` on the affordance `name`, of the kind `of`.
    fn form(&self, of: Of, name: &str, op: &str, sse: bool) -> Result<&Form> {
        let affordance = self.affordance(of, name)?;
        let how = if sse { " over server-sent events" } else { "" };
        affordance
            .form(op, sse)
            .ok_or_else(|| self.absent(format_args!("form to {op} `{name}`{how}")))
    }

    /// Its own form that performs `op`.
    fn own_form(&self, op: &str, sse: bool) -> Result<&Form> {
        let how = if sse { " over server-sent events" } else { "" };
        (self.description.form(op, sse))
            .ok_or_else(|| self.absent(format_args!("form to {op}{how}")))
    }

    fn absent(&self, what: fmt::Arguments<'_>) -> Error {
        Error::absent(&self.name, what)
    }
}
