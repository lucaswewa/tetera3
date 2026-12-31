//! What a Rust extension built as a library uses, L3 (P2.10, ADR-0029, ADR-0037):
//! [`export!`], which makes the library's one symbol from the extension's `register`, so that
//! the same code runs built into the server or loaded from a DLL, and an extension's crate
//! has no unsafe code of its own; and [`log`], the library's log, into the server's (P2.12).
//! The unsafe code on both sides of the C boundary is `tetera-ext-abi`'s, whose macro this
//! is.
//!
//! **An extension's library** is a crate under `extensions/<group>/ext-<name>`, built as a
//! `cdylib`, that depends on `tetera-ext-api` and on this crate alone, and takes the
//! workspace's lints, which forbid unsafe code:
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//!
//! [dependencies]
//! tetera-ext-api.workspace = true
//! tetera-ext-sdk.workspace = true
//!
//! [lints]
//! workspace = true
//! ```
//!
//! Its code registers what it provides, as an extension built into the server does, and
//! exports it once, with its ID and version as its package's manifest says them:
//!
//! ```ignore
//! use std::sync::Arc;
//! use tetera_ext_api::prelude::*;
//!
//! pub fn register(r: &mut Registrar) -> Result<()> {
//!     r.node(Arc::new(AddNode))
//! }
//!
//! tetera_ext_sdk::export!(
//!     About::new("org.example.numbers", "Numbers", Version::new(0, 1, 0)),
//!     register
//! );
//! ```
//!
//! Or, with an implementation of `tetera_ext_api::Extension` of its own, `Numbers`:
//! `tetera_ext_sdk::export!(Numbers);`.
//!
//! **What the server takes from a library,** so far:
//!
//! - **nodes,** run on the CPU, whose ports carry any value the pipeline has on the host:
//!   raw mosaics, images, masks, numbers, tables and JPEG images. Each node's step is
//!   prepared and run across the boundary; a failure keeps its kind, its message and the
//!   parameter it is about, and a panic is caught there and said as the step's error;
//! - **workflows** (P2.12), each run as a job, as the server's own are, and served as a Thing
//!   beside them. Its settings are checked by its schema, within the subset of JSON Schema
//!   the server checks, and then by its own check; so a setting's unit is given in its
//!   panel, as a schema's `unit` is outside the subset. Its run is the workflow API's, in the
//!   library, on an instrument whose every call crosses to the server's: its devices, its
//!   store, its settings, its lock, its clock. It is lent the devices only if its package's
//!   manifest names the `instrument` permission, and is refused each of their calls if not.
//!   Its job's cancel reaches it at once, and every wait it asks the server for ends with it.
//!   It writes its datasets through the server's store, as its job's, and since the
//!   extension API's 1.1 an artifact too large for one buffer in parts, a part at a time,
//!   through `attach_parts`, reading them back by `artifact_part` (ADR-0047). It can't
//!   stream the camera, as the server's preview does: it takes the preview's latest frame,
//!   or snaps;
//! - **panels and card types** (P2.12), as data, checked as the server checks its own;
//! - **devices** (P2.25): a camera, a stage or a light, each made by the server for its role
//!   as a device built into it is, and called through the HAL's trait, as [below](#devices).
//!
//! A library that registers anything else, an objective turret among them, is refused,
//! naming it, as is one built for another ABI, or built to abort on a panic, and one whose
//! workflow, panel, card type or device the server's own checks refuse, saying which and
//! why. The server loads the library once, and never unloads it.
//!
//! **A step's values** (P2.10b): its inputs are the host's, lent for its call alone, and it
//! is given a copy of each; its outputs are buffers the host makes, at the sizes of what it
//! gives back, which the glue fills. So a step may keep what it makes, but never what it is
//! given: one that keeps an input past its call, even its copy, fails that call, as a step
//! built into the server needn't. Nothing the library allocates crosses.
//!
//! **Building it:** `cargo build -p ext-<name>` puts `ext_<name>.dll` in `target\debug`. The
//! gates build every member that is a `cdylib` before the tests, which load the fixtures'
//! libraries (`extensions/fixtures/`).
//!
//! # Devices
//!
//! A third party's camera, stage or light (P2.25, ADR-0037) is written against
//! `tetera-ext-api` as a provider built into the server is: a `DeviceProvider`, registered
//! with `Registrar::device`, whose device is the HAL's `Camera`, `Stage` or `Illumination`.
//! Its package's manifest names its kind in what the extension provides, and the server's
//! configuration names the kind for its role, as it names a built-in's. The fixture
//! `extensions/fixtures/ext-fixture-devices` is the worked example, its devices the HAL's
//! fakes: a camera, a stage, a light, and a camera whose calls panic.
//!
//! ```ignore
//! use std::sync::Arc;
//! use tetera_ext_api::hal::fake::FakeCamera;
//! use tetera_ext_api::prelude::*;
//!
//! pub fn register(r: &mut Registrar) -> Result<()> {
//!     r.device(Arc::new(ExampleCamera::new()?))
//! }
//!
//! tetera_ext_sdk::export!(
//!     About::new("org.example.devices", "Devices", Version::new(0, 1, 0)),
//!     register
//! );
//!
//! struct ExampleCamera {
//!     descriptor: DeviceDescriptor,
//!     settings: Settings,
//! }
//!
//! impl ExampleCamera {
//!     fn new() -> Result<Self> {
//!         // Its settings, a type of its own read from the configuration's values.
//!         let settings = Settings::typed::<Rate>(1)?;
//!         let descriptor = DeviceDescriptor::new(
//!             "example-camera",
//!             Role::Camera,
//!             "Example camera",
//!             settings.schema().clone(),
//!         )
//!         .blurb("The HAL's fake camera, from a third party's library.");
//!         Ok(Self { descriptor, settings })
//!     }
//! }
//!
//! impl DeviceProvider for ExampleCamera {
//!     fn descriptor(&self) -> &DeviceDescriptor {
//!         &self.descriptor
//!     }
//!
//!     fn settings(&self) -> &Settings {
//!         &self.settings
//!     }
//!
//!     fn create(&self, setup: &Setup) -> Result<Device> {
//!         let rate: Rate = parse(setup.settings.clone())?;
//!         // On the server's clock, lent across.
//!         let camera = FakeCamera::new(setup.clock.clone(), rate.max_fps);
//!         Ok(Device::Camera(Arc::new(camera)))
//!     }
//! }
//! ```
//!
//! ```toml
//! # Its package's manifest.toml
//! [extension.provides]
//! devices = ["example-camera"]
//!
//! [rust]
//! library = "lib/ext_example_devices.dll"
//!
//! # The server's configuration
//! [devices]
//! camera = "example-camera"
//! ```
//!
//! What crosses the boundary, and what the server makes of it:
//!
//! - **Its descriptor and its settings' schema** cross as data as the library registers,
//!   and are checked as the server checks its own. Its settings are checked by their schema,
//!   then by its own check, and migrated by its own migrations, each a call across. An
//!   objective turret isn't taken from a library: its kind is refused, saying so.
//! - **`create`** is given its settings, as data, and the server's clock, lent across: the
//!   device's time and its waits are the server's, so its frames are stamped on the server's
//!   time, and a test's `ManualClock` drives it as it drives a device built in. The devices
//!   the server made before it aren't lent to it: its `setup.devices` is empty.
//! - **Its calls** come from any of the server's threads, at once, each one call across, so
//!   the device is `Send` and `Sync`, as the HAL's traits ask. A snap's or a wait's timeout
//!   and its cancel cross with it: its `Cancel` is cancelled as the server's caller's is. It
//!   keeps its timeout: the server waits for the call for its timeout and a grace of
//!   [`GRACE`](tetera_ext_abi::GRACE) more, then gives up on it, cancels it and fails the
//!   device, saying that it didn't keep its timeout.
//! - **Its frames** are the server's. The device makes them as a device built in does, a
//!   snap's or a stream's; the glue copies each into a buffer the server lends for it, from
//!   a pool of [`POOL`](tetera_ext_abi::POOL) at the frame's layout, and gives it back at
//!   once, so the device keeps none of the server's. When the server has none free, the
//!   frame is dropped, and the device's events say so, as `Dropped`. A buffer kept past its
//!   delivery, as only a library built without this crate could keep one, fails the device.
//! - **Its events** are pushed across into the server's channel for them, as it gives them.
//! - **A panic** in any of its calls is caught at the boundary, and is that call's error.
//!   The device is failed from then on: each of its calls is refused, saying why; what can't
//!   fail answers as it did last; and its status says why, as its `Error` event, which each
//!   subscriber who comes after is told first. The server goes on, and the library's other
//!   devices with it.
//! - **Dropped,** as the server drops it, the device is closed: its stream is stopped, the
//!   server's sink and buffers let go of, and the device dropped in the library. A call
//!   still running keeps it until it returns.
//! - **Its log,** through [`log`], is taken in its calls, on the thread the server calls on,
//!   as a node's is: not from the device's own threads, as a stream's.

pub use tetera_ext_abi::export;

/// ABI 1, the C boundary, as `tetera-ext-abi` defines it: for reading, as an extension's
/// crate calls none of it.
pub use tetera_ext_abi::abi;

/// A table claiming another ABI, for the host's tests (`ext-fixture-abi2`). Not for
/// extensions.
#[doc(hidden)]
pub use tetera_ext_abi::__export_abi;

/// The library's log (P2.12, ADR-0029): what its code writes into the server's log, at its
/// level, with the extension's ID, through the server's own.
///
/// A message is taken during a call the server makes of the library, on the thread it calls
/// on: as the extension registers what it provides, as a step is prepared or run, as a
/// workflow's settings are checked or its run runs. Elsewhere, on a thread of the library's
/// own or between the server's calls, there is no server to take it, and each function says
/// so, answering `false`. A workflow logs its run through its context, `ctx.info(…)`, whose
/// log is kept with its job; this log is the server's.
///
/// ```ignore
/// pub fn register(r: &mut Registrar) -> Result<()> {
///     tetera_ext_sdk::log::info!("registering {} nodes", 2);
///     r.node(Arc::new(AddNode))?;
///     r.node(Arc::new(ScaleNode))
/// }
/// ```
pub mod log {
    use tetera_ext_abi::abi::level;
    use tetera_ext_abi::glue;

    /// The macros, each formatting its message as `format!` does.
    pub use crate::{debug, error, info, warn};

    /// Writes `message` into the server's log as an error: whether the server took it.
    pub fn error(message: &str) -> bool {
        glue::log(level::ERROR, message)
    }

    /// Writes `message` into the server's log as a warning: whether the server took it.
    pub fn warn(message: &str) -> bool {
        glue::log(level::WARN, message)
    }

    /// Writes `message` into the server's log as information: whether the server took it.
    pub fn info(message: &str) -> bool {
        glue::log(level::INFO, message)
    }

    /// Writes `message` into the server's log as detail, for debugging: whether the server
    /// took it.
    pub fn debug(message: &str) -> bool {
        glue::log(level::DEBUG, message)
    }
}

/// Writes a message, formatted as `format!` does, into the server's log as an error, as
/// [`log::error`] does: whether the server took it.
#[macro_export]
macro_rules! error {
    ($($message:tt)+) => {
        $crate::log::error(&::std::format!($($message)+))
    };
}

/// Writes a message, formatted as `format!` does, into the server's log as a warning, as
/// [`log::warn`] does: whether the server took it.
#[macro_export]
macro_rules! warn {
    ($($message:tt)+) => {
        $crate::log::warn(&::std::format!($($message)+))
    };
}

/// Writes a message, formatted as `format!` does, into the server's log as information, as
/// [`log::info`] does: whether the server took it.
#[macro_export]
macro_rules! info {
    ($($message:tt)+) => {
        $crate::log::info(&::std::format!($($message)+))
    };
}

/// Writes a message, formatted as `format!` does, into the server's log as detail, for
/// debugging, as [`log::debug`] does: whether the server took it.
#[macro_export]
macro_rules! debug {
    ($($message:tt)+) => {
        $crate::log::debug(&::std::format!($($message)+))
    };
}

#[cfg(test)]
mod tests {
    use tetera_ext_api::prelude::*;

    fn register(_: &mut Registrar) -> Result<()> {
        Ok(())
    }

    // As an extension's crate exports itself: under the workspace's lints, which forbid
    // unsafe code, as this crate's are.
    crate::export!(
        About::new("org.example.sdk", "The SDK's test", Version::new(0, 1, 0)),
        register
    );

    #[test]
    fn export_builds_under_lints_that_forbid_unsafe_code_and_gives_a_table() {
        let table = tetera_extension();
        assert!(!table.is_null());
        assert_eq!(tetera_extension(), table, "the same table each time");
    }

    #[test]
    fn outside_the_servers_calls_the_log_says_no_server_took_it() {
        // A test's thread is in no call of the server's: there is none to take it. The
        // server's tests (`tetera-ext-abi`'s) see a library's log reach it in its calls.
        let taken = [
            crate::log::error("an error"),
            crate::log::warn("a warning"),
            crate::log::info("information"),
            crate::log::debug("detail"),
            crate::log::error!("an error, {}", 1),
            crate::log::warn!("a warning, {}", 2),
            crate::info!("information, {}", 3),
            crate::debug!("detail, {}", 4),
        ];
        assert_eq!(taken, [false; 8]);
    }
}
