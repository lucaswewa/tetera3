//! The test kit (P1.16): a `tetera-server` started per test, on a port the system picks, with
//! its own data root, settings and configuration; waits for a condition, with a time limit
//! only as a safety net; and fixtures that seed a data root.
//!
//! - **A [`Server`]** is the workspace's own `tetera-server`, run in a folder of its own in the
//!   temporary folder, which holds its configuration, `tetera.toml`, and its data root,
//!   `data`, and so its log and its settings. It listens on a port the system picks, and is
//!   ready once it answers, not after a time: [`Builder::start`] returns when it does. It is
//!   killed when it is dropped, and its folder removed; if the test is failing, the folder is
//!   kept, and what the server said last is printed.
//! - **The CPU,** with `TETERA_FORCE_CPU=1`, unless `TETERA_CUDA` is on in the test's
//!   environment, as the gates' GPU tests ask for.
//! - **The host unread, and power a dry run,** in every run: `TETERA_HOST_HEALTH=0`, so that
//!   the status doesn't read the machine's disk, memory and GPU, and no test's verdict depends
//!   on how loaded it is; and `[power] dry_run = true`, so that no test can restart a service
//!   or power the machine off (P2.16).
//! - **Its binary** is the one the workspace's build made, beside the test's own in the
//!   target folder, unless `TETERA_SERVER` names another ([`binary`]). Tests never call
//!   cargo, so it must be built first: `cargo test --workspace` builds it, as it does every
//!   binary of the workspace; `cargo test -p` a crate alone doesn't.
//! - **Waits** ([`wait`]) poll a condition until it holds, the time limit a net that only
//!   catches what would otherwise hang.
//! - **Fixtures** ([`DataRoot`]): files written or a folder copied into the data root before
//!   the server starts ([`Builder::seed`], [`Builder::seed_from`]).
//!
//! ```no_run
//! # async fn moves() -> Result<(), Box<dyn std::error::Error>> {
//! use serde_json::{Value, json};
//! use tetera_testkit::Server;
//!
//! let server = Server::builder().simulated().start_async().await?;
//! let stage = server.client().thing("stage").await?;
//! stage.run::<Value>("move_absolute", json!({"x": 50.0})).await?;
//! # Ok(())
//! # }
//! ```

pub mod binary;
mod config;
mod output;
mod root;
mod server;
pub mod wait;

pub use root::DataRoot;
pub use server::{Builder, START_NET, Server};

/// Whether a switch in the environment is on: `1`, `true`, `yes` or `on`, in any case, as
/// `tetera-compute` reads `TETERA_FORCE_CPU` and `TETERA_CUDA`.
pub fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        let v = v.trim();
        ["1", "true", "yes", "on"]
            .iter()
            .any(|on| v.eq_ignore_ascii_case(on))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_on_as_tetera_compute_reads_it() {
        for on in ["1", "true", "YES", " On "] {
            assert!(is_on(Some(on)), "{on}");
        }
        for off in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert!(!is_on(off), "{off:?}");
        }
    }
}
