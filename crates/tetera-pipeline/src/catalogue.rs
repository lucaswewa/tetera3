//! The nodes the engine has, as a list for people and for the app: each node's descriptor,
//! the extension that registered it, and why it can't run here, if it can't.

use crate::Engine;
use schemars::JsonSchema;
use serde::Serialize;
use tetera_node_api::Descriptor;

/// A node, as the engine lists it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Entry {
    /// What it declares.
    #[serde(flatten)]
    pub descriptor: Descriptor,
    /// The ID of the extension that registered it.
    pub by: String,
    /// Why it can't run here, if it can't: it runs on a GPU alone, and there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

impl Engine {
    /// Every node registered, by its ID, then its version.
    pub fn catalogue(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = (self.nodes().iter())
            .map(|(_, _, registered)| {
                let descriptor = registered.item.descriptor().clone();
                Entry {
                    unavailable: self.unavailable(&descriptor),
                    descriptor,
                    by: registered.by.clone(),
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            let key = |e: &Entry| (e.descriptor.id.clone(), e.descriptor.version.clone());
            key(a).cmp(&key(b))
        });
        entries
    }

    /// Why a node that declares `descriptor` can't run on this engine, if it can't.
    pub fn unavailable(&self, descriptor: &Descriptor) -> Option<String> {
        if descriptor.backends.cpu() || self.gpu().is_some() {
            return None;
        }
        Some(match self.compute().cuda() {
            Some(_) => "it runs on a GPU alone, and the engine runs on the CPU alone".to_owned(),
            None => format!(
                "it runs on a GPU alone, and there is none: the engine computes on {}",
                self.compute().why()
            ),
        })
    }
}
