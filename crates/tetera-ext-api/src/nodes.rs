//! The registry of nodes, by ID and then version: one ID may be registered at several
//! versions, and a recipe asks for one, or for the latest (Tetera's pipeline registry,
//! ported). It is the [`Catalog`] a recipe is checked against.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//! use tetera_ext_api::node::{Descriptor, Node, NoParameters, PortSpec, PortType, Step};
//!
//! struct Toy(Descriptor);
//!
//! impl Node for Toy {
//!     fn descriptor(&self) -> &Descriptor {
//!         &self.0
//!     }
//!
//!     fn prepare(&self, _: &serde_json::Value) -> Result<Box<dyn Step>> {
//!         Err(Error::internal("a toy runs nothing"))
//!     }
//! }
//!
//! let toy = |major| -> Arc<dyn Node> {
//!     let d = Descriptor::new("example.toy", Version::new(major, 0, 0), "A toy.")
//!         .output(PortSpec::new("x", PortType::Scalar, "A number."))
//!         .parameters::<NoParameters>();
//!     Arc::new(Toy(d))
//! };
//! let mut registrar = Registrar::new();
//! let about = About::new("org.example.toys", "Toys", Version::new(0, 1, 0));
//! registrar.install(&extension::from_fn(about, move |r| {
//!     r.node(toy(1))?;
//!     r.node(toy(2))
//! }))?;
//!
//! let nodes = registrar.nodes();
//! assert_eq!(nodes.find("example.toy", None)?.descriptor().version, Version::new(2, 0, 0));
//! let one = VersionReq::parse("^1")?;
//! assert_eq!(nodes.find("example.toy", Some(&one))?.descriptor().version, Version::new(1, 0, 0));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::registrar::Registered;
use semver::{Version, VersionReq};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_node_api::{Catalog, Descriptor, Node};

/// The nodes, by ID and then version, each with the extension that registered it.
#[derive(Clone, Default)]
pub struct NodeRegistry {
    by_id: BTreeMap<String, BTreeMap<Version, Registered<Arc<dyn Node>>>>,
}

impl NodeRegistry {
    /// The node `id` at `version`, if it is registered.
    pub fn get(&self, id: &str, version: &Version) -> Option<&Registered<Arc<dyn Node>>> {
        self.by_id.get(id)?.get(version)
    }

    /// The node `id` at the latest of its versions in `range`, or at its latest if no range
    /// is given. [`ErrorKind::NotFound`](tetera_core::ErrorKind) if there is no node `id`,
    /// or none of its versions is in `range`, naming those it has.
    pub fn find(&self, id: &str, range: Option<&VersionReq>) -> Result<&Arc<dyn Node>> {
        let versions = (self.by_id.get(id))
            .ok_or_else(|| Error::not_found(format!("no node `{id}` is registered")))?;
        let found =
            (versions.iter().rev()).find(|(version, _)| range.is_none_or(|r| r.matches(version)));
        match found {
            Some((_, registered)) => Ok(&registered.item),
            None => {
                let has: Vec<String> = versions.keys().map(Version::to_string).collect();
                let range = range.map_or_else(String::new, VersionReq::to_string);
                Err(Error::not_found(format!(
                    "node `{id}` has no version in {range}; the registry has {}",
                    has.join(", ")
                )))
            }
        }
    }

    /// Every node, by ID, then version, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Version, &Registered<Arc<dyn Node>>)> {
        (self.by_id.iter()).flat_map(|(id, versions)| {
            (versions.iter()).map(move |(version, r)| (id.as_str(), version, r))
        })
    }

    /// How many nodes there are, each version apart.
    pub fn len(&self) -> usize {
        self.by_id.values().map(BTreeMap::len).sum()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub(crate) fn insert(&mut self, node: Arc<dyn Node>, by: &str) {
        let (id, version) = {
            let d = node.descriptor();
            (d.id.to_string(), d.version.clone())
        };
        let registered = Registered {
            item: node,
            by: by.to_owned(),
        };
        self.by_id
            .entry(id)
            .or_default()
            .insert(version, registered);
    }
}

impl Catalog for NodeRegistry {
    fn versions(&self, id: &str) -> Vec<&dyn Node> {
        (self.by_id.get(id).into_iter())
            .flat_map(BTreeMap::values)
            .map(|r| r.item.as_ref())
            .collect()
    }
}

impl fmt::Debug for NodeRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self.iter().map(|(id, v, r)| (format!("{id} {v}"), &r.by));
        f.debug_map().entries(entries).finish()
    }
}

/// Whether `id` may be a node's, as [`Descriptor::check`] has it: two or more lower-case
/// words joined by dots. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why
/// not.
pub fn check_id(id: &str) -> Result<()> {
    // The descriptor's own check, so the rule is the node API's, whatever it becomes. A
    // node with no ports and no parameters fails it for its ID alone.
    Descriptor::new(id.to_owned(), Version::new(1, 0, 0), "-").check()
}
