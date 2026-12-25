//! The Python package's tests in `gate pr` (P2.11, ADR-0030): the worker's half of the
//! protocol, its frames in named file mappings, and the API an extension's author writes nodes
//! against, tested with pytest against a fake host written in Python.
//!
//! uv runs them in the package's own environment, `python/tetera_ext/.venv`, on the system's
//! Python 3.13, with the versions `uv.lock` pins. It fetches those from PyPI the first time;
//! the tests themselves never touch the network. A step that can't run fails, saying what to
//! install.

use super::{Outcome, Step};
use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// The step's name.
pub const NAME: &str = "the Python package's tests";

/// What uv is asked to run in the package's folder: pytest, in an environment just as the lock
/// says, and the lock as `pyproject.toml` says.
const ARGS: [&str; 3] = ["run", "--locked", "pytest"];

/// What to install when uv can't run.
const INSTALL: &str = "install uv 0.13 or later, and Python 3.13 from python.org, which the \
                       package's tests run on (ADR-0030)";

/// The package's step, in the workspace at `root`; none where there is no package.
pub fn steps(root: &Path) -> Vec<Step<'_>> {
    let package = root.join("python").join("tetera_ext");
    if !package.join("pyproject.toml").is_file() {
        return Vec::new();
    }
    vec![Step::new(NAME, move || run(&package))]
}

/// Runs the package's tests with uv.
fn run(package: &Path) -> Outcome {
    let path = env::var_os("PATH");
    let home = env::var_os("USERPROFILE");
    let Some(uv) = uv(path.as_deref(), home.as_deref(), Path::is_file) else {
        return Outcome::Failed(format!("uv isn't installed: {INSTALL}"));
    };
    let status = Command::new(uv)
        .args(ARGS)
        .current_dir(package)
        // An environment that is active is another's, not the package's.
        .env_remove("VIRTUAL_ENV")
        .status();
    outcome(status)
}

/// What came of uv's run: the step passes only if the tests all passed.
fn outcome(status: io::Result<ExitStatus>) -> Outcome {
    match status {
        Ok(status) if status.success() => Outcome::Passed(String::new()),
        Ok(status) => Outcome::Failed(failure(&status.to_string())),
        Err(error) => Outcome::Failed(format!("couldn't run uv: {error}; {INSTALL}")),
    }
}

/// uv: on the path, or where its installer puts it, `%USERPROFILE%\.local\bin`.
fn uv(
    path: Option<&OsStr>,
    home: Option<&OsStr>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let name = if cfg!(windows) { "uv.exe" } else { "uv" };
    let on_path = path
        .into_iter()
        .flat_map(env::split_paths)
        .map(|folder| folder.join(name));
    let installed = home.map(|home| Path::new(home).join(".local").join("bin").join(name));
    on_path
        .chain(installed)
        .find(|candidate| is_file(candidate))
}

/// What a run that failed says: the command, how it ended, and what may help.
fn failure(ended: &str) -> String {
    format!(
        "`uv {}` in python/tetera_ext ended with {ended}; if Python 3.13 is missing, install \
         it from python.org; if `uv.lock` is behind `pyproject.toml`, run `uv lock` there",
        ARGS.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn the_package_has_its_one_step() {
        let root = crate::workspace::root();
        let names: Vec<String> = steps(&root).into_iter().map(|s| s.name).collect();
        assert_eq!(names, [NAME]);
    }

    #[test]
    fn there_is_no_step_without_a_package() {
        assert!(steps(Path::new("no-such-folder")).is_empty());
    }

    #[test]
    fn the_tests_run_on_the_lock_as_it_is() {
        assert_eq!(ARGS, ["run", "--locked", "pytest"]);
    }

    fn joined(folders: &[&str]) -> OsString {
        env::join_paths(folders).unwrap()
    }

    #[test]
    fn uv_is_found_on_the_path_first_then_where_its_installer_puts_it() {
        let name = if cfg!(windows) { "uv.exe" } else { "uv" };
        let path = joined(&["first", "second"]);
        let home = OsString::from("home");
        let installed = Path::new("home").join(".local").join("bin").join(name);
        let second = Path::new("second").join(name);
        let found = |there: Vec<PathBuf>| {
            uv(Some(&path), Some(&home), |p: &Path| {
                there.iter().any(|t| t == p)
            })
        };
        assert_eq!(found(vec![second.clone(), installed.clone()]), Some(second));
        assert_eq!(found(vec![installed.clone()]), Some(installed.clone()));
        assert_eq!(found(Vec::new()), None);
        assert_eq!(uv(None, Some(&home), |p| p == installed), Some(installed));
        assert_eq!(uv(None, None, |_| true), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_step_fails_when_a_test_fails_or_uv_cant_run() {
        use std::os::windows::process::ExitStatusExt;
        assert!(matches!(
            outcome(Ok(ExitStatus::from_raw(0))),
            Outcome::Passed(_)
        ));
        let failed = outcome(Ok(ExitStatus::from_raw(1)));
        assert!(matches!(&failed, Outcome::Failed(why) if why.contains("ended with exit code: 1")));
        let missing = outcome(Err(io::Error::from(io::ErrorKind::NotFound)));
        assert!(
            matches!(&missing, Outcome::Failed(why) if why.starts_with("couldn't run uv: ")
                && why.contains("Python 3.13"))
        );
    }

    #[test]
    fn a_failed_run_names_its_command_and_what_may_help() {
        let text = failure("exit code: 1");
        assert!(
            text.starts_with(
                "`uv run --locked pytest` in python/tetera_ext ended with exit code: 1;"
            ),
            "{text}"
        );
        assert!(
            text.contains("Python 3.13") && text.contains("uv lock"),
            "{text}"
        );
        assert!(INSTALL.contains("uv 0.13") && INSTALL.contains("Python 3.13"));
    }
}
