//! Thing Descriptions (W3C TD 1.1), as teta-wot writes them: the parts the client reads.
//!
//! Every URL the client uses for a Thing comes from its description's forms and links,
//! resolved against the client's root, never against the description's `base`, which
//! teta-wot writes from the request's `Host` (ADR-0022). A form's `op` names what it does,
//! as `readproperty`; one of server-sent events has the `subprotocol` `sse`; a WebSocket's
//! form, at `ws://…/{thing}/ws`, is the Thing's own socket.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The media type of an MJPEG stream's link.
pub const MJPEG: &str = "multipart/x-mixed-replace";

/// The media type of a binary stream's link, whose `subprotocol` is `websocket`.
pub const BINARY: &str = "application/octet-stream";

/// A Thing's description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThingDescription {
    /// Its title, for people.
    pub title: String,
    /// Its stable ID, as teta-wot makes it from the server's and the Thing's names.
    #[serde(default)]
    pub id: Option<String>,
    /// What it is, for people.
    #[serde(default)]
    pub description: Option<String>,
    /// The URL teta-wot resolves its own paths against: never read here (above).
    #[serde(default)]
    pub base: Option<String>,
    /// Its properties, by name.
    #[serde(default)]
    pub properties: BTreeMap<String, Affordance>,
    /// Its actions, by name.
    #[serde(default)]
    pub actions: BTreeMap<String, Affordance>,
    /// Its events, by name.
    #[serde(default)]
    pub events: BTreeMap<String, Affordance>,
    /// The forms for the Thing as a whole, such as `observeallproperties`.
    #[serde(default)]
    pub forms: Vec<Form>,
    /// Its other resources: MJPEG streams, their viewers, binary streams.
    #[serde(default)]
    pub links: Vec<Link>,
}

impl ThingDescription {
    /// The first of its own forms that performs `op` over HTTP ([`find`]).
    pub fn form(&self, op: &str, sse: bool) -> Option<&Form> {
        find(&self.forms, op, sse)
    }

    /// Its link of media type `media_type` named `name`, the last part of its path, as
    /// `mjpeg_stream` for `/api/v1/preview/mjpeg_stream`.
    pub fn link(&self, media_type: &str, name: &str) -> Option<&Link> {
        (self.links.iter()).find(|link| link.is(media_type) && last_segment(&link.href) == name)
    }

    /// The names of its links of media type `media_type`.
    pub fn links_of(&self, media_type: &str) -> Vec<&str> {
        (self.links.iter())
            .filter(|link| link.is(media_type))
            .map(|link| last_segment(&link.href))
            .collect()
    }
}

/// A property, an action or an event: its forms, and the rest of what describes it
/// (`title`, `type`, `readOnly`, `observable`, `input`, `output`, `data`, …) as it came.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Affordance {
    /// Where and how its operations are performed.
    #[serde(default)]
    pub forms: Vec<Form>,
    /// Everything else in its description.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Affordance {
    /// The first of its forms that performs `op` over HTTP ([`find`]).
    pub fn form(&self, op: &str, sse: bool) -> Option<&Form> {
        find(&self.forms, op, sse)
    }

    /// The first of its forms that performs `op` over a WebSocket.
    pub fn socket_form(&self, op: &str) -> Option<&Form> {
        (self.forms.iter()).find(|form| form.performs(op) && is_websocket(&form.href))
    }

    /// Its title, if it has one.
    pub fn title(&self) -> Option<&str> {
        self.rest.get("title").and_then(Value::as_str)
    }

    /// Its member `name`, as `input`, `readOnly` or `unit`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.rest.get(name)
    }

    /// Whether a property is read-only.
    pub fn is_read_only(&self) -> bool {
        self.get("readOnly").and_then(Value::as_bool) == Some(true)
    }

    /// Whether a property is observable.
    pub fn is_observable(&self) -> bool {
        self.get("observable").and_then(Value::as_bool) == Some(true)
    }

    /// Whether an action's input is an object, so that none given is `{}`.
    pub fn takes_an_object(&self) -> bool {
        let input = self.get("input");
        input.and_then(|i| i.get("type")).and_then(Value::as_str) == Some("object")
    }
}

/// Where and how to perform an operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Form {
    /// A path, such as `/api/v1/stage/position`, a template, as
    /// `/api/v1/action_invocations/{id}`, or a URL.
    pub href: String,
    /// The operations it performs, such as `readproperty`.
    #[serde(default, deserialize_with = "one_or_many")]
    pub op: Vec<String>,
    /// `sse` for server-sent events.
    #[serde(default)]
    pub subprotocol: Option<String>,
    /// The media type of what it takes and answers, if not JSON.
    #[serde(default, rename = "contentType")]
    pub content_type: Option<String>,
}

impl Form {
    /// Whether it performs `op`.
    pub fn performs(&self, op: &str) -> bool {
        self.op.iter().any(|o| o == op)
    }

    /// Its `href` with each `{name}` of its template replaced by `variables`' value, encoded.
    /// A name without a value is left as it is.
    pub fn expand(&self, variables: &[(&str, &str)]) -> String {
        let mut href = self.href.clone();
        for (name, value) in variables {
            href = href.replace(&format!("{{{name}}}"), &encode(value));
        }
        href
    }
}

/// A link to another of the Thing's resources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// Its path, or URL.
    pub href: String,
    /// Its media type, such as `multipart/x-mixed-replace`.
    #[serde(default, rename = "type")]
    pub media_type: Option<String>,
    /// How it relates to the Thing: `alternate` for a stream.
    #[serde(default)]
    pub rel: Option<String>,
    /// `websocket`, for a binary stream.
    #[serde(default)]
    pub subprotocol: Option<String>,
    /// Everything else: a binary stream's `parameters`, their schema.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Link {
    /// Whether its media type is `media_type`, its parameters aside.
    pub fn is(&self, media_type: &str) -> bool {
        (self.media_type.as_deref())
            .and_then(|t| t.split(';').next())
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(media_type))
    }
}

/// The first of `forms` that performs `op` over HTTP: with `sse`, only a form of server-sent
/// events counts, and without it, none does. A WebSocket's form never counts.
pub fn find<'a>(forms: &'a [Form], op: &str, sse: bool) -> Option<&'a Form> {
    forms.iter().find(|form| {
        let events = form.subprotocol.as_deref() == Some("sse");
        form.performs(op) && events == sse && !is_websocket(&form.href)
    })
}

/// Whether `href` is a WebSocket's.
fn is_websocket(href: &str) -> bool {
    let scheme = href.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("ws" | "wss"))
}

/// The last part of `href`'s path: a link's name.
fn last_segment(href: &str) -> &str {
    let path = href.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}

/// `value` percent-encoded for a path segment: what isn't unreserved (RFC 3986) is escaped.
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `op` as teta-wot writes it, one operation or a list.
fn one_or_many<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Ops {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Ops::deserialize(deserializer)? {
        Ops::One(op) => vec![op],
        Ops::Many(ops) => ops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A description as teta-wot writes one, cut down: a property with its three forms, an
    /// action with its invocations', and an MJPEG stream with its viewer.
    fn stage() -> ThingDescription {
        serde_json::from_value(json!({
            "title": "Stage",
            "base": "http://elsewhere:5000/",
            "properties": {"position": {
                "type": "object", "readOnly": true, "observable": true,
                "forms": [
                    {"href": "/api/v1/stage/position", "op": ["readproperty"]},
                    {"href": "/api/v1/stage/position", "op": ["observeproperty", "unobserveproperty"], "subprotocol": "sse"},
                    {"href": "ws://elsewhere:5000/api/v1/stage/ws", "op": ["observeproperty"]},
                ],
            }},
            "actions": {"move_absolute": {
                "input": {"type": "object"},
                "forms": [
                    {"href": "/api/v1/stage/move_absolute", "op": "invokeaction"},
                    {"href": "/api/v1/action_invocations/{id}", "op": ["queryaction", "cancelaction"]},
                ],
            }},
            "forms": [{"href": "/api/v1/stage/properties", "op": ["observeallproperties"], "subprotocol": "sse"}],
            "links": [
                {"href": "/api/v1/stage/view", "rel": "alternate", "type": "multipart/x-mixed-replace"},
                {"href": "/api/v1/stage/view/viewer", "rel": "alternate", "type": "text/html"},
                {"href": "/api/v1/stage/raw", "rel": "alternate", "type": "application/octet-stream", "subprotocol": "websocket", "parameters": {"type": "object"}},
            ],
        }))
        .unwrap()
    }

    #[test]
    fn forms_are_found_by_their_operation_and_whether_they_are_events() {
        let td = stage();
        let position = &td.properties["position"];
        assert_eq!(
            position.form("readproperty", false).unwrap().href,
            "/api/v1/stage/position"
        );
        assert!(position.form("observeproperty", true).is_some());
        // The WebSocket's form is no form of HTTP.
        assert!(position.form("observeproperty", false).is_none());
        assert!(
            position
                .socket_form("observeproperty")
                .unwrap()
                .href
                .starts_with("ws://")
        );
        assert!(position.is_read_only() && position.is_observable());
        let action = &td.actions["move_absolute"];
        assert!(
            action.form("invokeaction", false).is_some(),
            "one op, not a list"
        );
        assert!(action.takes_an_object());
        assert!(td.form("observeallproperties", true).is_some());
        assert!(td.form("readallproperties", false).is_none());
    }

    #[test]
    fn a_template_is_expanded_its_values_encoded() {
        let td = stage();
        let query = td.actions["move_absolute"]
            .form("queryaction", false)
            .unwrap();
        assert_eq!(
            query.expand(&[("id", "a b/c")]),
            "/api/v1/action_invocations/a%20b%2Fc"
        );
        assert_eq!(query.expand(&[]), "/api/v1/action_invocations/{id}");
    }

    #[test]
    fn links_are_found_by_their_media_type_and_name() {
        let td = stage();
        assert_eq!(td.links_of(MJPEG), ["view"]);
        assert_eq!(td.link(MJPEG, "view").unwrap().href, "/api/v1/stage/view");
        assert!(td.link(MJPEG, "raw").is_none());
        let raw = td.link(BINARY, "raw").unwrap();
        assert_eq!(raw.subprotocol.as_deref(), Some("websocket"));
        assert_eq!(raw.rest["parameters"], json!({"type": "object"}));
        assert_eq!(last_segment("/api/v1/x/y/?q#f"), "y");
    }
}
