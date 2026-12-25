//! The Windows service (P2.15, ADR-0031): the server installed as the service [`NAME`], run
//! as LocalSystem (plan Q5) and started at boot, and run by the Service Control Manager,
//! whose stop ends it gracefully. Installing it needs an administrator, and the owner's word
//! on this laptop; the tests run the service's code without installing it.
//!
//! A skeleton until P2.15 (docs/phases/m2.md): [`run`] leaves every start to the console.
//! The server's [`crate::run`] asks it first, and the service serves through
//! [`crate::listen`] as the console does, so that P2.15 changes neither.

use crate::Cli;
use serde::Deserialize;
use std::process::ExitCode;

/// The service's name in the Service Control Manager.
pub const NAME: &str = "Tetera";

/// The service's options on the server's command line: none until P2.15, which adds
/// `--install` and `--uninstall`.
#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct Args {}

/// The configuration's `[service]` table: empty until P2.15.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// Runs what `cli` asks of the service, if it asks for the service: installs or uninstalls
/// it, or, started by the Service Control Manager, serves until it is stopped. Its exit code
/// then; none when the server is to run in the console, as every start does until P2.15.
pub fn run(_cli: &Cli) -> Option<ExitCode> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn until_p2_15_every_start_runs_in_the_console() {
        let cli = Cli::parse_from(["tetera-server", "--port", "5004"]);
        assert_eq!(cli.service, Args::default());
        assert!(run(&cli).is_none());
    }
}
