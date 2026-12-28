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
//! - [`fake`]: a fake controller after grblHAL's documentation and P0.06's session on
//!   grblHAL's simulator, on a clock, for the tests.
//!
//! P2.07's part, on the controller (ADR-0026):
//!
//! - [`stage`]: [`GrblStage`], the HAL's `Stage`: moves and jogs in µm, homing, halts, alarms
//!   held until it is homed, and reconnecting once the link is lost.
//! - [`provider`]: the device provider [`KIND`], where the controller is, and its panel.
//!
//! The server installs this crate as the extension `tetera.grbl` (ADR-0015), so [`register`]
//! gives it the provider `grbl`.

pub mod codes;
pub mod controller;
pub mod fake;
pub mod link;
pub mod parse;
pub mod player;
pub mod provider;
pub mod record;
pub mod stage;
mod watch;

pub use controller::{Answer, Controller, Event, Greeting, Options, Pace, RealTime, Reply, Ticket};
pub use fake::{FakeController, FakeOptions, Homing};
pub use link::{Address, Got, Link, Lost, Port, SerialPort, TcpPort};
pub use parse::{BuildInfo, Report, Settings, State, Welcome};
pub use player::{Player, Timing};
pub use provider::{GrblSettings, GrblStages, VERSION};
pub use record::{Recorder, Session};
pub use stage::{GrblStage, StageOptions};

use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// The device kind this crate provides, as a configuration's `[devices]` names it.
pub const KIND: &str = "grbl";

/// Registers what this crate provides, as the server installs it, as the extension
/// `tetera.grbl`: the device provider [`KIND`].
pub fn register(r: &mut Registrar) -> Result<()> {
    r.device(Arc::new(GrblStages::new()?))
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
