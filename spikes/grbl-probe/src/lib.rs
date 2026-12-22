//! P0.06's spike: what a grblHAL controller says and does, recorded from grblHAL's own
//! simulator over TCP, for P2.06's protocol and fake while the stage isn't connected.
//!
//! - [`parse`] reads the welcome line, `$I`, `$$`, status reports and the other lines, as
//!   grbl 1.1's and grblHAL's documentation describe them, and refuses what it can't read,
//!   naming the field;
//! - [`record`] keeps the session, every exchange with its time, and writes it as text;
//! - [`link`] talks to a controller over TCP, or over any stream of bytes;
//! - [`sim`] finds the simulator where the owner unpacks it and runs it on a port;
//! - [`probe`] runs the steps, each noting what it found.
//!
//! `cargo run` runs every step and writes `session.txt`; the tests that start the simulator
//! run only with `TETERA_GRBL_SIM=1`. The unit tests' fake controller answers over pipes.

#[cfg(test)]
mod fake;
pub mod link;
pub mod parse;
pub mod probe;
pub mod record;
pub mod sim;
