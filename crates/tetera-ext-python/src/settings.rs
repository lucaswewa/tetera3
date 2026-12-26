//! The server's configuration's `[python]` table: where uv is, whether it may reach the
//! network, and how long each thing a worker does may take, in seconds.

use serde::{Deserialize, Deserializer};
use std::path::PathBuf;
use std::time::Duration;

/// `[python]`: where uv is, whether it may reach the network, and the times allowed, in
/// seconds. A table that leaves a value out has its default, and one that names anything
/// else is refused.
///
/// ```toml
/// [python]
/// uv = 'C:\Tools\uv.exe'
/// offline = true
/// run_s = 30
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// uv, which makes the environments: this file, or else the one `TETERA_UV` names, or
    /// `uv.exe` on the `PATH`, or `%USERPROFILE%\.local\bin\uv.exe`, where uv's installer
    /// puts it.
    pub uv: Option<PathBuf>,
    /// Whether uv is kept off the network as it makes an environment: then what the lock
    /// names must be in uv's cache already. Off by default.
    pub offline: bool,
    /// How long making an environment may take, `environment_s`: 600 s.
    #[serde(rename = "environment_s", deserialize_with = "seconds")]
    pub environment: Duration,
    /// How long a worker may take to start, `start_s`: to import its module and describe its
    /// nodes, 120 s.
    #[serde(rename = "start_s", deserialize_with = "seconds")]
    pub start: Duration,
    /// How long a node's run may take, `run_s`, unless the node names its own limit, its
    /// `timeout_s`: 120 s. Past it, the worker is ended, and started again for a later run.
    #[serde(rename = "run_s", deserialize_with = "seconds")]
    pub run: Duration,
    /// The pause before a worker that failed is started again, `restart_s`: 1 s, doubled at
    /// each failure in a row after that, up to `restart_most_s`. A run that succeeds ends the
    /// row.
    #[serde(rename = "restart_s", deserialize_with = "seconds")]
    pub restart: Duration,
    /// The longest pause before a worker is started again, `restart_most_s`: 60 s.
    #[serde(rename = "restart_most_s", deserialize_with = "seconds")]
    pub restart_most: Duration,
    /// How long a workflow's run may go on once its job is cancelled, `grace_s`: 10 s. Past
    /// it, the run is stopped, and its worker with it (P2.12b).
    #[serde(rename = "grace_s", deserialize_with = "seconds")]
    pub grace: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            uv: None,
            offline: false,
            environment: Duration::from_secs(600),
            start: Duration::from_secs(120),
            run: Duration::from_secs(120),
            restart: Duration::from_secs(1),
            restart_most: Duration::from_secs(60),
            grace: Duration::from_secs(10),
        }
    }
}

impl Settings {
    /// The pause before a worker is started again, after `failures` failures in a row, the
    /// first 1: [`Settings::restart`], doubled at each after the first, at most
    /// [`Settings::restart_most`].
    pub fn pause(&self, failures: u32) -> Duration {
        let doubled = 2_u32.saturating_pow(failures.saturating_sub(1));
        (self.restart.saturating_mul(doubled)).min(self.restart_most.max(self.restart))
    }
}

/// A time in seconds, above 0, as a [`Duration`].
fn seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    let s = f64::deserialize(deserializer)?;
    Duration::try_from_secs_f64(s)
        .ok()
        .filter(|d| !d.is_zero())
        .ok_or_else(|| serde::de::Error::custom(format!("a time in seconds above 0, not {s}")))
}
