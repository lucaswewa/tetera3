//! What crosses ABI 1 as JSON: an extension's [`Description`], and a [`Failure`].
//!
//! - **The description** says who the extension is and everything it registers: each node's
//!   and each workflow's descriptor whole, each panel and each card type whole (P2.12), and
//!   each device provider by its kind, so that the host can refuse what it can't take from a
//!   library by name. A field it doesn't know refuses the description.
//! - **A failure** keeps what a caller acts on across the boundary: an error's kind, its
//!   message, the context it passed through, and the pointer to the parameter it is about,
//!   which a recipe's check places it by.

use serde::{Deserialize, Serialize};
use tetera_core::{Error, ErrorKind};
use tetera_ext_api::About;
use tetera_ext_api::registrar::{Registrar, What};
use tetera_node_api::node::{At, pointer_of};

/// What an extension's library gives: who it is, and what it registered as it was installed
/// in the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    /// Who it says it is.
    pub about: About,
    /// Its nodes, each its descriptor as JSON.
    #[serde(default)]
    pub nodes: Vec<serde_json::Value>,
    /// Its device providers, by kind.
    #[serde(default)]
    pub devices: Vec<Named>,
    /// Its workflows, each its descriptor as JSON (P2.12).
    #[serde(default)]
    pub workflows: Vec<serde_json::Value>,
    /// Its panels, each as JSON (P2.12).
    #[serde(default)]
    pub panels: Vec<serde_json::Value>,
    /// Its card types, each as JSON (P2.12).
    #[serde(default)]
    pub card_types: Vec<serde_json::Value>,
}

/// A thing an extension registers, by its ID, and what more a later ABI says of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
    /// Its ID.
    pub id: String,
    /// What more is said of it.
    #[serde(flatten)]
    pub more: serde_json::Map<String, serde_json::Value>,
}

impl Description {
    /// What `registrar`, holding one extension, `about`, holds.
    pub fn of(about: About, registrar: &Registrar) -> serde_json::Result<Self> {
        let mut description = Self {
            about,
            nodes: Vec::new(),
            devices: Vec::new(),
            workflows: Vec::new(),
            panels: Vec::new(),
            card_types: Vec::new(),
        };
        for (_, _, node) in registrar.nodes().iter() {
            let descriptor = serde_json::to_value(node.item.descriptor())?;
            description.nodes.push(descriptor);
        }
        for (_, workflow) in registrar.workflows().iter() {
            let descriptor = serde_json::to_value(workflow.item.descriptor())?;
            description.workflows.push(descriptor);
        }
        for (_, panel) in registrar.panels().iter() {
            description.panels.push(serde_json::to_value(&panel.item)?);
        }
        for (_, card) in registrar.card_types().iter() {
            description
                .card_types
                .push(serde_json::to_value(&card.item)?);
        }
        for listed in registrar.list() {
            if listed.what == What::Device {
                description.devices.push(Named {
                    id: listed.id,
                    more: serde_json::Map::new(),
                });
            }
        }
        Ok(description)
    }

    /// Everything it registers that this Tetera can't take from a library, each as an error
    /// names it: each device provider, as `the device `sim-camera`` (P2.25 takes them).
    pub fn others(&self) -> Vec<String> {
        (self.devices.iter())
            .map(|named| format!("the device `{}`", named.id))
            .collect()
    }
}

/// Why a call failed, as it crosses: an error's kind, message, context and pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Its kind.
    pub kind: ErrorKind,
    /// Its own message.
    pub message: String,
    /// The context it passed through, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    /// The JSON Pointer to the parameter it is about, if it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

impl Failure {
    /// An internal failure that says `message`.
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Internal,
            message: message.into(),
            context: Vec::new(),
            at: None,
        }
    }

    /// An invalid argument that says `message`.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::InvalidArgument,
            ..Self::internal(message)
        }
    }

    /// `error`, as it crosses.
    pub fn of(error: &Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.message().to_owned(),
            context: error.contexts().map(str::to_owned).collect(),
            at: pointer_of(error).map(str::to_owned),
        }
    }

    /// The failure `text` says: its JSON, or, if it isn't one, an internal failure that says
    /// the text.
    pub fn read(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_else(|_| Self::internal(text))
    }

    /// As JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| self.message.clone())
    }

    /// Its message with its context, outermost first: as the error it is prints.
    pub fn said(&self) -> String {
        let mut said = String::new();
        for what in &self.context {
            said.push_str(what);
            said.push_str(": ");
        }
        said.push_str(&self.message);
        said
    }

    /// The error it is: its kind, message, context and pointer as they were.
    pub fn into_error(self) -> Error {
        let mut error = Error::new(self.kind, self.message);
        if let Some(at) = self.at {
            error = error.with_source(At(at));
        }
        for what in self.context.into_iter().rev() {
            error = error.context(what);
        }
        error
    }

    /// The failures `all` said, as one: the first's kind and pointer, and every one's words,
    /// joined by `; `. None, if there are none.
    pub fn joined(all: &[Failure]) -> Option<Failure> {
        let first = all.first()?;
        if all.len() == 1 {
            return Some(first.clone());
        }
        let said: Vec<String> = all.iter().map(Failure::said).collect();
        Some(Failure {
            kind: first.kind,
            message: said.join("; "),
            context: Vec::new(),
            at: first.at.clone(),
        })
    }
}
