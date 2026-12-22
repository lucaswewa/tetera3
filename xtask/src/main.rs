//! Tetera3's own tooling, run as `cargo xtask <command>`: the gates, the layer, clock and
//! ownership checks, and the doctor (CLAUDE.md, "Gates"). It is tooling, not product, so the
//! clock rule doesn't cover it.

mod clock;
mod doctor;
mod gate;
mod git;
mod glob;
mod layers;
mod owners;
mod stamp;
mod workspace;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <command>

  gate quick [--base <rev>]               before each commit
  gate pr [--base <rev>] [--phase <id>]   before each pull request
  layers                                  layers, restricted dependencies, lints, folders
  clock                                   no direct clock calls outside tetera-core
  owners [--base <rev>] [--phase <id>]    the branch changes only its phase's paths
  doctor [--load]                         what this machine lacks; --load reads the GPU's clock under load

--base is where the branch's changes are counted from: origin/main unless given.
--phase is the phase to check: the one the branch is named for unless given.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&workspace::root(), &args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(root: &Path, args: &[String]) -> Result<ExitCode, String> {
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::FAILURE);
    };
    match command.as_str() {
        "gate" => {
            let Some((which, rest)) = rest.split_first() else {
                return Err(format!("say which gate, quick or pr\n\n{USAGE}"));
            };
            gate::run(root, which, &Options::parse(rest)?)
        }
        "layers" => {
            no_arguments(rest)?;
            Ok(layers::check_workspace(root)?.report("layers"))
        }
        "clock" => {
            no_arguments(rest)?;
            Ok(clock::check_workspace(root)?.report("clock"))
        }
        "owners" => Ok(owners::check_branch(root, &Options::parse(rest)?)?.report("owners")),
        "doctor" => Ok(doctor::run(root, rest)),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    }
}

fn no_arguments(rest: &[String]) -> Result<(), String> {
    match rest.first() {
        Some(argument) => Err(format!("unexpected argument `{argument}`")),
        None => Ok(()),
    }
}

/// The options the gates and the ownership check share.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Where the branch's changes are counted from.
    pub base: String,
    /// The phase to check, when not the one the branch is named for.
    pub phase: Option<String>,
}

impl Options {
    /// Reads `--base <rev>` and `--phase <id>`.
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Options {
            base: "origin/main".to_string(),
            phase: None,
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--base" => {
                    options.base = args.next().ok_or("--base needs a revision")?.clone();
                }
                "--phase" => {
                    let id = args
                        .next()
                        .ok_or("--phase needs a phase's id, such as P0.08")?;
                    let phase = owners::normalize_phase(id)
                        .ok_or_else(|| format!("`{id}` isn't a phase's id, such as P0.08"))?;
                    options.phase = Some(phase);
                }
                other => return Err(format!("unexpected argument `{other}`")),
            }
        }
        Ok(options)
    }
}

/// What a check found.
#[derive(Debug)]
pub struct Findings {
    /// What was checked, or why the check was skipped.
    pub summary: String,
    /// Each problem, ready to print.
    pub problems: Vec<String>,
    /// Whether the check didn't apply.
    pub skipped: bool,
}

impl Findings {
    /// The result of a check that ran.
    pub fn new(summary: impl Into<String>, problems: Vec<String>) -> Self {
        Findings {
            summary: summary.into(),
            problems,
            skipped: false,
        }
    }

    /// A check that didn't apply, and why.
    pub fn skipped(reason: impl Into<String>) -> Self {
        Findings {
            summary: reason.into(),
            problems: Vec::new(),
            skipped: true,
        }
    }

    fn report(&self, name: &str) -> ExitCode {
        for problem in &self.problems {
            println!("{problem}");
        }
        if self.skipped {
            println!("{name}: skipped: {}", self.summary);
            ExitCode::SUCCESS
        } else if self.problems.is_empty() {
            println!("{name}: ok ({})", self.summary);
            ExitCode::SUCCESS
        } else {
            let problems = count(self.problems.len(), "problem");
            println!("{name}: {problems} ({})", self.summary);
            ExitCode::FAILURE
        }
    }
}

/// "1 problem", "2 problems".
pub fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_default_to_origin_main_and_the_branchs_phase() {
        let options = Options::parse(&[]).unwrap();
        assert_eq!(options.base, "origin/main");
        assert_eq!(options.phase, None);
    }

    #[test]
    fn options_take_a_base_and_a_phase_in_either_spelling() {
        let options = Options::parse(&strings(&["--base", "HEAD~2", "--phase", "1.13"])).unwrap();
        assert_eq!(options.base, "HEAD~2");
        assert_eq!(options.phase.as_deref(), Some("P1.13"));
    }

    #[test]
    fn options_refuse_what_they_dont_know() {
        assert!(Options::parse(&strings(&["--phase", "thirteen"])).is_err());
        assert!(Options::parse(&strings(&["--base"])).is_err());
        assert!(Options::parse(&strings(&["--fast"])).is_err());
    }

    #[test]
    fn counts_are_singular_or_plural() {
        assert_eq!(count(1, "problem"), "1 problem");
        assert_eq!(count(3, "problem"), "3 problems");
    }
}
