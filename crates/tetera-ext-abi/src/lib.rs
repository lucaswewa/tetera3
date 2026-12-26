//! The Rust ABI, L2 (P2.10, ADR-0029): an extension's library loaded, and the C boundary
//! both sides of it share. All the unsafe code on either side of the boundary is in this
//! crate, so that an extension's crate, through `tetera-ext-sdk`, has none of its own.
//!
//! - [`abi`]: ABI 1, the tables, values and statuses both sides agree on. One symbol,
//!   `tetera_extension`, gives a table of a version both sides check; the host owns every
//!   buffer, and lends each once for a call; a panic is caught at the boundary and said as an
//!   error.
//! - [`json`]: what crosses as JSON, an extension's description and a failure.
//! - **The host's side:** [`load`] loads a library and checks it, as a [`Library`], an
//!   [`Extension`](tetera_ext_api::Extension) the registrar installs. Its nodes are proxies
//!   in the host's registry, beside the stock nodes, their steps run across the boundary on
//!   every value the pipeline has on the host: frames, images, masks, numbers, tables and
//!   JPEG images (P2.10b). Its workflows are proxies too, run as jobs as the server's own
//!   are, on an instrument whose calls the host answers, the devices lent only with the
//!   manifest's `instrument` permission; its panels and card types are checked as the
//!   host's own (P2.12). Its device providers are proxies in the host's registry, beside the
//!   built-in ones, and each device they make a proxy of the HAL's camera, stage or light,
//!   whose calls go across, its frames written into buffers the host lends, its events
//!   pushed into the proxy's channel, and its faults its own, never the server's (P2.25,
//!   ADR-0037). **A library is never unloaded.**
//! - **The library's side:** [`export!`], which an extension's crate uses through
//!   `tetera_ext_sdk::export!`. It makes the library's one symbol from the extension's
//!   `register`, as the server installs one built into it, so that the same code is an
//!   extension in the server or in a DLL. A workflow's run is the workflow API's own, in the
//!   library, on proxies of the host's devices and services. A device is made by its
//!   provider in the library, lent the host's clock, and kept behind a handle the host's
//!   proxy holds.
//!
//! An extension's library, as `tetera-ext-sdk`'s documentation has it whole:
//!
//! ```ignore
//! use tetera_ext_api::prelude::*;
//!
//! pub fn register(r: &mut Registrar) -> Result<()> {
//!     // r.node(...), as the server's extensions register theirs.
//!     Ok(())
//! }
//!
//! tetera_ext_sdk::export!(
//!     About::new("org.example.numbers", "Numbers", Version::new(0, 1, 0)),
//!     register
//! );
//! ```
//!
//! On the host's side, as `tetera-ext-host` loads a package's library:
//!
//! ```no_run
//! use tetera_ext_api::prelude::*;
//!
//! # fn main() -> Result<()> {
//! let about = About::new("org.example.numbers", "Numbers", Version::new(0, 1, 0));
//! let mut library = tetera_ext_abi::load(about, "lib/ext_numbers.dll".as_ref())?;
//! library.check(&Default::default())?; // the manifest's `provides`
//! library.permit(&[]); // and its `permissions`
//! let mut registrar = Registrar::new();
//! registrar.install(&library)?;
//! # Ok(())
//! # }
//! ```

pub mod abi;
mod asks;
mod calls;
mod devices;
#[doc(hidden)]
pub mod glue;
mod host;
pub mod json;
mod kept;
mod library;
mod nodes;
mod remote;
mod side;
mod values;
mod workflows;

pub use devices::GRACE;
pub use host::{MAX_OUTPUT, MAX_OUTPUTS};
pub use library::{Library, load};
pub use side::POOL;

/// The extension API, for what [`export!`] expands into.
#[doc(hidden)]
pub use tetera_ext_api as __api;

/// Exports an extension as the library's one symbol, `tetera_extension`, and its table. Use
/// it once, in a crate built as a `cdylib`; the crate needs no unsafe code of its own.
///
/// - `export!(about, register)`: the extension `about`, an expression making its
///   [`About`](tetera_ext_api::About), which registers with `register`, a
///   `fn(&mut Registrar) -> Result<()>`, as the server installs one built into it with
///   [`extension::from_fn`](tetera_ext_api::extension::from_fn). Its ID and version must be
///   its package's manifest's.
/// - `export!(extension)`: `extension`, an expression making an
///   [`Extension`](tetera_ext_api::Extension) of one's own.
///
/// The extension is made the first time the server asks for the table, and kept as long as
/// the library: so it is shared between threads.
#[macro_export]
macro_rules! export {
    ($about:expr, $register:expr $(,)?) => {
        $crate::export!($crate::__api::extension::from_fn($about, $register));
    };
    ($extension:expr $(,)?) => {
        /// The library's one symbol: its table of ABI 1 (ADR-0029).
        #[unsafe(no_mangle)]
        pub extern "C" fn tetera_extension() -> *const $crate::abi::ExtensionTable {
            $crate::__table!(|| -> ::std::boxed::Box<dyn $crate::__api::Extension> {
                ::std::boxed::Box::new($extension)
            })
        }
    };
}

/// Exports a table claiming ABI `$abi`, for the host's tests of a library built for another
/// ABI: nothing of it but its version is read. Not for extensions.
#[doc(hidden)]
#[macro_export]
macro_rules! __export_abi {
    ($abi:expr) => {
        /// A table of another ABI, for the host's tests.
        #[unsafe(no_mangle)]
        pub extern "C" fn tetera_extension() -> *const $crate::abi::ExtensionTable {
            $crate::__slot!(Slot);
            static TABLE: $crate::abi::ExtensionTable = $crate::glue::table_of::<Slot>($abi);
            &TABLE
        }
    };
}

/// The table of ABI 1 of the extension that `$make`, a `fn() -> Box<dyn Extension>`, makes,
/// in a slot of its own: what [`export!`] gives, and what the tests make in the process. Not
/// for extensions.
#[doc(hidden)]
#[macro_export]
macro_rules! __table {
    ($make:expr) => {{
        $crate::__slot!(Slot);
        static TABLE: $crate::abi::ExtensionTable =
            $crate::glue::table_of::<Slot>($crate::abi::ABI);
        $crate::glue::entry(&TABLE, <Slot as $crate::glue::Slot>::state(), $make)
    }};
}

/// A slot named `$slot`, a type whose state is its own static. Not for extensions.
#[doc(hidden)]
#[macro_export]
macro_rules! __slot {
    ($slot:ident) => {
        struct $slot;
        impl $crate::glue::Slot for $slot {
            fn state() -> &'static $crate::glue::State {
                static STATE: $crate::glue::State = $crate::glue::State::new();
                &STATE
            }
        }
    };
}

#[cfg(test)]
mod tests;
