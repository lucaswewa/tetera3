//! The grblHAL stage, L2 (plan §4.3, P2.06, P2.07): a controller over USB serial or TCP, its
//! protocol, and the HAL's `Stage` on it, on grblHAL's own simulator until the stage is
//! connected (Q2, R5).
//!
//! P2.06's part, the protocol, with every exchange recorded and no simulator needed
//! (ADR-0026):
//!
//! - [`link`]: a serial port by its name, through `serial2`, or TCP, or any [`Port`]; a reader
//!   thread that hands on each line with its time.
//! - [`controller`]: lines answered `ok` or `error:N` in order and kept within the
//!   controller's buffer, an error's repeats, the real-time bytes, resets, homing, reports at
//!   a pace and the controller's silence, and the greeting a sender owes grblHAL.
//! - [`parse`] and [`codes`]: every field of a report, `$$`, `$I`, the welcome, alarms and
//!   errors.
//! - [`record`] and [`player`]: a session's recorder, as P0.06's spike wrote them, and its
//!   player, for P2.20.
//! - [`fake`]: a fake controller after grblHAL's documentation, on a clock, for the tests
//!   here and P2.07's.
//!
//! [`register`] registers nothing yet: P2.07 adds the device provider. The server installs
//! this crate as the extension `tetera.grbl` (ADR-0015), so the provider `grbl` is there once
//! P2.07 fills it in, with no change to the server.

pub mod codes;
pub mod controller;
pub mod fake;
pub mod link;
pub mod parse;
pub mod player;
pub mod record;
mod watch;

pub use controller::{Answer, Controller, Event, Greeting, Options, Pace, RealTime, Reply, Ticket};
pub use fake::{FakeController, FakeOptions, Homing};
pub use link::{Address, Got, Link, Lost, Port, SerialPort, TcpPort};
pub use parse::{BuildInfo, Report, Settings, State, Welcome};
pub use player::{Player, Timing};
pub use record::{Recorder, Session};

use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "grbl";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.grbl`: nothing until P2.07, then the device provider [`KIND`].
pub fn register(_r: &mut Registrar) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::version;

    #[test]
    fn it_installs_as_an_extension() {
        let mut registrar = Registrar::new();
        let about = About::new("tetera.grbl", "tetera-grbl", version::version());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        assert!(tetera_ext_api::devices::check_kind(KIND).is_ok());
    }
}
