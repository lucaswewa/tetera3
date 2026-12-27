//! Loading (ADR-0029): an extension's library loaded, checked against ABI 1 and described, as
//! an [`Extension`] the registrar installs. **A library is never unloaded:** one that ran
//! code in the process stays, as unloading it isn't safe.
//!
//! The checks, in order:
//!
//! 1. **The library** loads, by its full path, with Windows' search for its own DLLs kept to
//!    its folder and the system's: a DLL beside the server, or on the `PATH`, is never one of
//!    a library's.
//! 2. **Its symbol,** `tetera_extension`, is there, and gives a table.
//! 3. **Its ABI,** the table's first field, is this Tetera's, before anything else of the
//!    table is read; then its size holds ABI 1's functions.
//! 4. **Its description,** asked for through the host's table, is ABI 1's JSON: it says it is
//!    its manifest's extension, at its manifest's version, built against an extension API
//!    this Tetera offers. Each node is a descriptor the pipeline checks, its ports carrying
//!    values ABI 1 has, run on the CPU. Each workflow, each panel and each card type passes
//!    the check the host's registrar gives its own, and a workflow's settings have a schema
//!    the host can check (P2.12). Each device provider passes the check the host gives its
//!    own, [`devices::check`](tetera_ext_api::devices::check), for a camera, a stage or a
//!    light: the objective turret waits for a phase that needs it (P2.25, ADR-0037).
//!
//! What it registers is checked against its manifest's `provides` by [`Library::check`],
//! before the registrar installs it. What the manifest lends it, its `permissions`, is given
//! by [`Library::permit`], beside the check: a workflow of a library lent nothing is refused
//! the instrument (P2.12).

use crate::abi::{self, ExtensionTable, Status};
use crate::devices::ProxyProvider;
use crate::host::{Call, HOST};
use crate::json::Description;
use crate::nodes::{ProxyNode, Shared};
use crate::workflows::ProxyWorkflow;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_ext_api::data::CardType;
use tetera_ext_api::devices::DeviceDescriptor;
use tetera_ext_api::panels::PanelEntry;
use tetera_ext_api::workflow::{Role, WorkflowDescriptor};
use tetera_ext_api::{About, Extension, Permission, Provides, Registrar, cards, version};
use tetera_node_api::{Backends, Descriptor, Encoding, PortType};

/// An extension's library, loaded and checked: an extension the registrar installs, which
/// registers the library's nodes, workflows and device providers, each a proxy that calls
/// the library, and its panels and card types, which are data.
#[derive(Debug)]
pub struct Library {
    /// Who it is, as its package's manifest says.
    about: About,
    /// Where it was loaded from, in full.
    path: PathBuf,
    /// Its table, and its extension's ID.
    shared: Arc<Shared>,
    /// Its nodes' descriptors, checked.
    nodes: Vec<Descriptor>,
    /// Its workflows' descriptors, checked.
    workflows: Vec<WorkflowDescriptor>,
    /// Its panels, checked.
    panels: Vec<PanelEntry>,
    /// Its card types, checked.
    card_types: Vec<CardType>,
    /// Its device providers' descriptors, checked.
    devices: Vec<DeviceDescriptor>,
    /// What its manifest lends it.
    permissions: Vec<Permission>,
}

impl Library {
    /// Where it was loaded from, in full.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The nodes it registers.
    pub fn nodes(&self) -> &[Descriptor] {
        &self.nodes
    }

    /// The workflows it registers, by their descriptors.
    pub fn workflows(&self) -> &[WorkflowDescriptor] {
        &self.workflows
    }

    /// The panels it registers.
    pub fn panels(&self) -> &[PanelEntry] {
        &self.panels
    }

    /// The card types it registers.
    pub fn card_types(&self) -> &[CardType] {
        &self.card_types
    }

    /// The device providers it registers, by their descriptors.
    pub fn devices(&self) -> &[DeviceDescriptor] {
        &self.devices
    }

    /// What its manifest lends it: none, until [`Library::permit`] gives it some.
    pub fn permissions(&self) -> &[Permission] {
        &self.permissions
    }

    /// Lends it what `permissions`, its manifest's, name, in place of what it was lent, as
    /// the host loads it, before the registrar installs it: the workflows it registers then
    /// have what it is lent. They use the instrument, the stage, the camera, the light and
    /// the objective, only if it is lent [`Permission::Instrument`]: without it, each such
    /// call of a run is refused, saying so.
    pub fn permit(&mut self, permissions: &[Permission]) {
        self.permissions = permissions.to_vec();
    }

    /// Whether it registers what its manifest provides, `provides`: every node it names,
    /// whatever the versions, every workflow and panel by its ID, every card type by its
    /// name and every device provider by its kind, and no other.
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying what differs.
    pub fn check(&self, provides: &Provides) -> Result<()> {
        let nodes: BTreeSet<&str> = self.nodes.iter().map(|d| d.id.as_ref()).collect();
        let workflows = self.workflows.iter().map(|w| w.id.as_str()).collect();
        let panels = self.panels.iter().map(|p| p.id.as_str()).collect();
        let card_types = self.card_types.iter().map(|c| c.name.as_str()).collect();
        let devices = self.devices.iter().map(|d| d.kind.as_str()).collect();
        let lists = [
            ("devices", &devices, &provides.devices),
            ("nodes", &nodes, &provides.nodes),
            ("workflows", &workflows, &provides.workflows),
            ("panels", &panels, &provides.panels),
            ("card types", &card_types, &provides.card_types),
        ];
        let mut problems = Vec::new();
        for (what, registered, provided) in lists {
            let provided: BTreeSet<&str> = provided.iter().map(String::as_str).collect();
            if *registered != provided {
                problems.push(format!(
                    "it registers {what} {:?}, and its manifest provides {:?}",
                    Vec::from_iter(registered),
                    Vec::from_iter(provided)
                ));
            }
        }
        if problems.is_empty() {
            return Ok(());
        }
        Err(refused(
            &self.about,
            &self.path,
            format!(
                "doesn't register what its manifest provides: {}",
                problems.join("; ")
            ),
        ))
    }
}

impl Extension for Library {
    fn about(&self) -> About {
        self.about.clone()
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        for descriptor in &self.nodes {
            r.node(Arc::new(ProxyNode {
                shared: self.shared.clone(),
                descriptor: descriptor.clone(),
            }))?;
        }
        let instrument = self.permissions.contains(&Permission::Instrument);
        for descriptor in &self.workflows {
            let shared = self.shared.clone();
            r.workflow(Arc::new(ProxyWorkflow::new(
                shared,
                descriptor.clone(),
                instrument,
            )))?;
        }
        for panel in &self.panels {
            r.panel(panel.clone())?;
        }
        for card in &self.card_types {
            r.card_type(card.clone())?;
        }
        for descriptor in &self.devices {
            let shared = self.shared.clone();
            r.device(Arc::new(ProxyProvider::new(shared, descriptor.clone())))?;
        }
        Ok(())
    }
}

/// The library at `library`, the code of the extension `about` (its package's manifest),
/// loaded and checked against ABI 1, as an extension the registrar installs. Check what it
/// registers against the manifest's `provides` with [`Library::check`] before installing it.
///
/// Refused, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) naming the extension
/// and the library, if it won't load, has no `tetera_extension`, is built for another ABI,
/// or describes itself as something else, or as what this Tetera can't take from a library:
/// a workflow, a panel, a card type or a device provider the host's registrar would refuse
/// among them, or an objective turret, saying which, and why. A failure of its own as it
/// describes itself, as its `register` failing or panicking, is of the kind it says, with
/// its words. It is lent nothing, until [`Library::permit`] gives it what its manifest lends
/// it.
#[allow(unsafe_code)]
pub fn load(about: About, library: &Path) -> Result<Library> {
    let path = std::path::absolute(library)
        .map_err(|e| refused(&about, library, format!("has no full path: {e}")))?;
    let table = open(&path).map_err(|why| refused(&about, &path, why))?;
    // SAFETY: the table is the library's own, from its `tetera_extension`, and the library is
    // never unloaded.
    unsafe { from_table(about, &path, table) }
}

/// A refusal of `about`'s library at `path`, for `why`.
fn refused(about: &About, path: &Path, why: impl fmt::Display) -> Error {
    Error::invalid_argument(format!(
        "extension `{}`'s library `{}` {why}",
        about.id,
        path.display()
    ))
}

/// Where Windows looks for a library's own DLLs: the library's folder, then the system's.
#[cfg(windows)]
pub(crate) const SEARCH: u32 = libloading::os::windows::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
    | libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32;

/// The table of the library at `path`, a full path, which stays loaded for good; or why
/// not, to follow its path.
#[cfg(windows)]
#[allow(unsafe_code)]
fn open(path: &Path) -> std::result::Result<*const ExtensionTable, String> {
    use libloading::os::windows::Library;
    // SAFETY: loading a library runs its initialisers in this process. An extension is
    // trusted code, installed by Tetera's user, its package checked first (P2.09).
    let library = unsafe { Library::load_with_flags(path, SEARCH) }
        .map_err(|e| format!("can't be loaded: {e}"))?;
    // Never unloaded, whatever the checks find: it may have run code already.
    let library: &'static Library = Box::leak(Box::new(library));
    // SAFETY: the symbol, if it is there, is an `Entry`: every extension's library exports it
    // so, and the table it gives says its ABI before anything else of it is read.
    let entry = unsafe { library.get::<abi::Entry>(abi::SYMBOL) }
        .map_err(|_| "has no `tetera_extension`".to_owned())?;
    // SAFETY: as above: it takes nothing, and gives its table's address, or null.
    Ok(unsafe { (*entry)() })
}

/// None, but on Windows.
#[cfg(not(windows))]
fn open(_: &Path) -> std::result::Result<*const ExtensionTable, String> {
    Err("can't be loaded: this Tetera loads extensions' libraries on Windows alone".to_owned())
}

/// The extension `about`, from the library at `path`'s table, `table`: checked against ABI 1
/// and described.
///
/// # Safety
///
/// `table` must be null, or point at a table of some ABI, which begins with its version, and
/// lives as long as the process: in ABI 1, an [`ExtensionTable`] of the size its header says.
#[allow(unsafe_code)]
pub(crate) unsafe fn from_table(
    about: About,
    path: &Path,
    table: *const ExtensionTable,
) -> Result<Library> {
    let refuse = |why: String| refused(&about, path, why);
    if table.is_null() {
        return Err(refuse(
            "gave no table from `tetera_extension`: making its extension panicked".into(),
        ));
    }
    // SAFETY: a table of any ABI begins with its version, and its size after it in ABI 1, as
    // the caller promises; checked non-null.
    let (version, size) = unsafe { abi::read_header(table.cast()) };
    if version != abi::ABI {
        return Err(refuse(format!(
            "is built for ABI {version}, and this Tetera loads ABI {}",
            abi::ABI
        )));
    }
    let size = size.unwrap_or_default();
    if size < ExtensionTable::FROZEN {
        return Err(refuse(format!(
            "has a table of {size} bytes, and ABI 1's has at least {}: it is built against an \
             older ABI 1, and must be built again",
            ExtensionTable::FROZEN
        )));
    }
    // SAFETY: an ABI 1 table, holding its functions, which lives as long as the process.
    let table: &'static ExtensionTable = unsafe { &*table };
    let json = describe(&about, path, table)?;
    let isnt = |e: serde_json::Error| refuse(format!("gave a description that isn't ABI 1's: {e}"));
    // Who it says it is first, and the API it asks for: a library built for a later 1.x, which
    // may describe more than this Tetera reads, is refused by its range, naming both versions.
    let said = serde_json::from_str::<Said>(&json).map_err(isnt)?.about;
    if (&said.id, &said.version) != (&about.id, &about.version) {
        return Err(refuse(format!(
            "says it is `{}` {}, and its manifest says `{}` {}",
            said.id, said.version, about.id, about.version
        )));
    }
    version::check(&said.extension_api)
        .map_err(|e| refuse(format!("is refused: {}", e.message())))?;
    let description: Description = serde_json::from_str(&json).map_err(isnt)?;
    let nodes = (description.nodes.into_iter())
        .map(|json| node(json).map_err(|why| refuse(format!("describes {why}"))))
        .collect::<Result<Vec<_>>>()?;
    let shared = Arc::new(Shared {
        id: about.id.clone(),
        table,
    });
    let workflows = (description.workflows.into_iter())
        .map(|json| workflow(&shared, json).map_err(|why| refuse(format!("describes {why}"))))
        .collect::<Result<Vec<_>>>()?;
    let panels = (description.panels.into_iter())
        .map(|json| panel(json).map_err(|why| refuse(format!("describes {why}"))))
        .collect::<Result<Vec<_>>>()?;
    let card_types = (description.card_types.into_iter())
        .map(|json| card_type(json).map_err(|why| refuse(format!("describes {why}"))))
        .collect::<Result<Vec<_>>>()?;
    let devices = (description.devices.into_iter())
        .map(|json| device(&shared, json).map_err(|why| refuse(format!("describes {why}"))))
        .collect::<Result<Vec<_>>>()?;
    Ok(Library {
        about,
        path: path.to_owned(),
        shared,
        nodes,
        workflows,
        panels,
        card_types,
        devices,
        permissions: Vec::new(),
    })
}

/// The first step of reading a description: who the library says it is, every other field
/// let through.
#[derive(Deserialize)]
struct Said {
    about: About,
}

/// What `json` is, as a `T`, named `what` as it is found by `key`: or why it isn't, to follow
/// "describes".
fn read<T: DeserializeOwned>(
    json: serde_json::Value,
    what: &str,
    key: &str,
) -> std::result::Result<(T, String), String> {
    let named = (json.get(key).and_then(|id| id.as_str()))
        .map_or_else(|| format!("a {what}"), |id| format!("{what} `{id}`"));
    let read = serde_json::from_value(json)
        .map_err(|e| format!("{named}, which isn't one as this Tetera reads it: {e}"))?;
    Ok((read, named))
}

/// `message`, the error of the host's check of `named`, without the name it begins with,
/// as the refusal names it already.
fn refusal_of(named: &str, error: &Error) -> String {
    let message = error.message();
    let said = (message.strip_prefix(named))
        .and_then(|rest| rest.strip_prefix(": "))
        .unwrap_or(message);
    format!("{named}, which the host refuses: {said}")
}

/// The workflow `json` describes, of `shared`'s library, checked as the host's registrar
/// checks one: its descriptor, its panel and its settings, whose schema the host must
/// check, as they are untyped here. Or why not, to follow "describes".
fn workflow(
    shared: &Arc<Shared>,
    json: serde_json::Value,
) -> std::result::Result<WorkflowDescriptor, String> {
    let (descriptor, named): (WorkflowDescriptor, _) = read(json, "workflow", "id")?;
    let proxy = ProxyWorkflow::new(shared.clone(), descriptor.clone(), false);
    tetera_ext_api::workflow::workflow::check(&proxy).map_err(|e| refusal_of(&named, &e))?;
    Ok(descriptor)
}

/// The device provider `json` describes, of `shared`'s library, checked as the host checks
/// its own, its settings by its schema: a camera, a stage or a light, as ABI 1 takes no other
/// (ADR-0037). Or why not, to follow "describes".
fn device(
    shared: &Arc<Shared>,
    json: serde_json::Value,
) -> std::result::Result<DeviceDescriptor, String> {
    let (descriptor, named): (DeviceDescriptor, _) = read(json, "device", "kind")?;
    if descriptor.role == Role::Objective {
        return Err(format!(
            "{named}, an objective turret, which this Tetera doesn't take from a library: it \
             takes a camera, a stage or a light"
        ));
    }
    let proxy = ProxyProvider::new(shared.clone(), descriptor.clone());
    tetera_ext_api::devices::check(&proxy).map_err(|e| refusal_of(&named, &e))?;
    Ok(descriptor)
}

/// The panel `json` is, checked as the host's registrar checks one: or why not, to follow
/// "describes".
fn panel(json: serde_json::Value) -> std::result::Result<PanelEntry, String> {
    let (panel, named): (PanelEntry, _) = read(json, "panel", "id")?;
    panel.check().map_err(|e| refusal_of(&named, &e))?;
    Ok(panel)
}

/// The card type `json` is, checked as the host's registrar checks one: or why not, to
/// follow "describes".
fn card_type(json: serde_json::Value) -> std::result::Result<CardType, String> {
    let (card, named): (CardType, _) = read(json, "card type", "name")?;
    cards::check(&card).map_err(|e| refusal_of(&named, &e))?;
    Ok(card)
}

/// The description `table` gives through the host's table.
#[allow(unsafe_code)]
fn describe(about: &About, path: &Path, table: &'static ExtensionTable) -> Result<String> {
    let mut call = Call::to(&about.id);
    // SAFETY: the host's table is static, and the call outlives the call to `describe`.
    let status = unsafe { (table.describe)(&HOST, call.ctx()) };
    match status {
        Status::OK if call.failures.is_empty() => {
            (call.described.take()).ok_or_else(|| refused(about, path, "described nothing"))
        }
        // An answer of OK to a call the host refused part of is a failure all the same.
        Status::OK | Status::FAILED | Status::PANICKED => {
            let why = call.why();
            Err(Error::new(
                why.kind,
                format!(
                    "extension `{}`'s library `{}` can't describe itself: {}",
                    about.id,
                    path.display(),
                    why.said()
                ),
            ))
        }
        Status(other) => Err(refused(
            about,
            path,
            format!("answered `describe` with {other}, which ABI 1 has no status for"),
        )),
    }
}

/// Whether ABI 1 carries what a port of `ty` carries: every value the pipeline has on the
/// host. A kind of port a later pipeline has, ABI 1 may not.
pub(crate) fn carried(ty: &PortType) -> bool {
    match ty {
        PortType::Raw
        | PortType::Image { .. }
        | PortType::Mask
        | PortType::Scalar
        | PortType::Table => true,
        PortType::Encoded { format } => matches!(format, Encoding::Jpeg),
        _ => false,
    }
}

/// The node `json` describes, checked: one the pipeline takes from a library. Or why not,
/// to follow "describes".
fn node(json: serde_json::Value) -> std::result::Result<Descriptor, String> {
    let id = (json.get("id").and_then(|id| id.as_str()))
        .map_or_else(|| "a node".to_owned(), |id| format!("node `{id}`"));
    let mut descriptor: Descriptor = serde_json::from_value(json)
        .map_err(|e| format!("{id}, whose descriptor isn't one: {e}"))?;
    let named = format!("node `{}` version `{}`", descriptor.id, descriptor.version);
    descriptor
        .check()
        .map_err(|e| format!("{named}, which is refused: {}", e.message()))?;
    let ports = [
        ("input", &descriptor.inputs),
        ("output", &descriptor.outputs),
    ];
    for (side, ports) in ports {
        if let Some(port) = (ports.iter()).find(|p| !carried(&p.ty)) {
            return Err(format!(
                "{named}, whose {side} `{}` is {}, which ABI 1 has no kind for",
                port.name, port.ty
            ));
        }
    }
    match descriptor.backends {
        Backends::Cpu => {}
        Backends::Both => {
            tracing::info!("{named} runs on the CPU alone, as every library's node does");
            descriptor.backends = Backends::Cpu;
        }
        Backends::Gpu => {
            return Err(format!(
                "{named}, which runs on a GPU alone: this Tetera runs a library's nodes on the \
                 CPU"
            ));
        }
    }
    Ok(descriptor)
}
