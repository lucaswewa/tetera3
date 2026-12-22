//! The doctor, `cargo xtask doctor [--load]`: what this laptop has and lacks to build, test
//! and run Tetera3, and what to run or install for each (`docs/phases/m0.md`, P0.07).
//!
//! Every check reads the machine through a [`Probe`], so tests answer for it. The doctor
//! only reads: it changes no setting, installs nothing and moves no device. What it
//! suggests, the owner runs.

mod devices;
mod machine;
mod probe;
#[cfg(test)]
mod tests;
mod tools;

pub use probe::{Probe, System};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// When a check's subject is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Now: missing fails the doctor.
    Now,
    /// From the phase or milestone named: missing is only reported.
    From(&'static str),
}

/// How a check came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// There, and as it should be.
    Ok,
    /// There, but worth a look.
    Warn,
    /// Not there.
    Missing,
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// What was checked.
    pub name: &'static str,
    /// How it came out.
    pub status: Status,
    /// What was found, and what to do when something is wrong.
    pub detail: String,
    /// When it is needed.
    pub need: Need,
}

/// What a check is of: its name, and when it is needed. It makes the check's line.
#[derive(Clone, Copy, Debug)]
pub struct Of(pub &'static str, pub Need);

impl Of {
    fn line(self, status: Status, detail: impl Into<String>) -> Check {
        let (name, need, detail) = (self.0, self.1, detail.into());
        Check {
            name,
            status,
            detail,
            need,
        }
    }

    /// It is there, as it should be.
    pub fn ok(self, detail: impl Into<String>) -> Check {
        self.line(Status::Ok, detail)
    }

    /// It is there, but worth a look.
    pub fn warn(self, detail: impl Into<String>) -> Check {
        self.line(Status::Warn, detail)
    }

    /// It isn't there.
    pub fn missing(self, detail: impl Into<String>) -> Check {
        self.line(Status::Missing, detail)
    }
}

/// Runs the doctor: `--load` also measures the GPU's clock under a load of its own.
pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let load = match parse(args) {
        Ok(load) => load,
        Err(message) => {
            eprintln!("error: {message}\nusage: cargo xtask doctor [--load]");
            return ExitCode::FAILURE;
        }
    };
    let groups = checks(&System::new(root), root, load);
    print!("{}", report(&groups));
    if passes(groups.iter().flat_map(|(_, checks)| checks)) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Whether the doctor's arguments ask for `--load`.
pub fn parse(args: &[String]) -> Result<bool, String> {
    match args {
        [] => Ok(false),
        [flag] if flag == "--load" => Ok(true),
        [other, ..] => Err(format!("unexpected argument `{other}`")),
    }
}

/// Every check, in its group.
pub fn checks(probe: &dyn Probe, root: &Path, load: bool) -> Vec<(&'static str, Vec<Check>)> {
    vec![
        ("Tools", tools::checks(probe, root)),
        ("GPU and power", machine::gpu_and_power(probe, load)),
        ("Memory and disk", machine::memory_and_disk(probe, root)),
        ("Devices", devices::checks(probe, root)),
    ]
}

/// Whether nothing needed now is missing.
pub fn passes<'a>(checks: impl IntoIterator<Item = &'a Check>) -> bool {
    !checks
        .into_iter()
        .any(|c| c.need == Need::Now && c.status == Status::Missing)
}

/// The report, a line for each check under its group's heading.
pub fn report(groups: &[(&str, Vec<Check>)]) -> String {
    let mut out = String::new();
    let mut lacking = Vec::new();
    for (group, checks) in groups {
        out += &format!("{group}\n");
        for c in checks {
            let status = match c.status {
                Status::Ok => "ok",
                Status::Warn => "warn",
                Status::Missing => "MISSING",
            };
            let need = match (c.status, c.need) {
                (Status::Ok, _) | (_, Need::Now) => String::new(),
                (_, Need::From(when)) => format!(" (needed from {when})"),
            };
            out += &format!("  {status:<8} {:<16} {}{need}\n", c.name, c.detail);
            if c.status == Status::Missing && c.need == Need::Now {
                lacking.push(c.name);
            }
        }
    }
    match lacking.as_slice() {
        [] => out += "\nEverything needed now is here.\n",
        names => out += &format!("\nNeeded now and missing: {}.\n", names.join(", ")),
    }
    out
}

/// Where the build's targets go: `CARGO_TARGET_DIR`, or the workspace's `target`.
fn target_dir(probe: &dyn Probe, root: &Path) -> PathBuf {
    probe
        .env("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("target"), PathBuf::from)
}

/// The main checkout, when `root` is a worktree under its `.claude\worktrees`; else `root`.
fn checkout(root: &Path) -> &Path {
    let worktrees = root.parent().filter(|p| p.ends_with(".claude/worktrees"));
    worktrees.and_then(|w| w.parent()?.parent()).unwrap_or(root)
}

/// The first line of a command's output, trimmed.
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default().trim()
}
