//! `tetera-server-samples`: `tetera-server` with the sample extensions (P1.29) installed, built
//! only with the feature `samples`, beside the plain server. The app's end-to-end tests start it
//! where a test asks for the samples (P1.30), and it is how to try them by hand. Its options are
//! the plain server's, and `--help` lists them.

use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    tetera_server::run(&tetera_server::Cli::parse())
}
