//! The Python package's tests in `gate pr` (P2.11, ADR-0030): the worker's half of the
//! protocol, its frames in named file mappings, and the API an extension's author writes nodes
//! against, tested with pytest against a fake host written in Python.
//!
//! uv runs them in the package's own environment, `python/tetera_ext/.venv`, on the system's
//! Python 3.13, with the versions `uv.lock` pins. It fetches those from PyPI the first time;
//! the tests themselves never touch the network. A step that can't run fails, saying what to
//! install.
//!
//! **The Python fixtures' environments** (P2.11b), before the tests, in both gates: uv makes an
//! environment for each fixture of `tetera-ext-python`'s tests from its lock, in
//! `target\python-fixtures`, fetching what its cache lacks, so that the tests, which make
//! their own environments with uv offline, find every package in uv's cache and never reach
//! the network themselves. Made already, they are checked in a moment. `gate quick` skips the
//! step when no changed crate's tests make environments from the fixtures.

use super::{Outcome, Scope, Step, manifest_of, names, test_scope};
use crate::git;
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

/// The step that makes the Python fixtures' environments.
pub const ENVIRONMENTS: &str = "the Python fixtures' environments";

/// The folder of `tetera-ext-python`'s fixtures, in the workspace.
const FIXTURES: [&str; 4] = ["crates", "tetera-ext-python", "tests", "fixtures"];

/// What uv is asked to make a fixture's environment with: as `tetera-ext-python` makes an
/// extension's, frozen to its lock, from the system's Python alone; but on the network, to
/// fill uv's cache, which the tests then take from offline.
const SYNC: [&str; 10] = [
    "sync",
    "--frozen",
    "--no-dev",
    "--no-install-project",
    "--no-config",
    "--link-mode",
    "copy",
    "--python-preference",
    "only-system",
    "--no-python-downloads",
];

/// The crate whose tests make environments from the fixtures, as do those of the crates that
/// name it.
const CRATE: &str = "tetera-ext-python";

/// The step that makes the environments of the Python fixtures in the workspace at `root`,
/// before the tests, which make their own offline; none where there are no fixtures.
///
/// Given `since`, the base that `gate quick` counts its changes from, the step is skipped when
/// no crate changed since then has tests that make environments from the fixtures. `gate pr`,
/// which tests the whole workspace, gives none.
pub fn environments(root: &Path, since: Option<String>) -> Vec<Step<'_>> {
    let fixtures = fixtures(root);
    if fixtures.is_empty() {
        return Vec::new();
    }
    let made = root.join("target").join("python-fixtures");
    vec![Step::new(ENVIRONMENTS, move || {
        if let Some(base) = &since {
            let scope = match git::changed_files(root, base) {
                Ok(files) => test_scope(&files, |dir| root.join(dir).join("Cargo.toml").is_file()),
                // The tests' step says why, and tests the whole workspace, which needs them.
                Err(_) => Scope::Workspace,
            };
            if let Some(why) = unneeded(&scope, |package| manifest_of(root, package)) {
                return Outcome::Skipped(why);
            }
        }
        make(&fixtures, &made)
    })]
}

/// Why the tests of `scope` need none of the fixtures' environments, if they need none: none
/// of its crates is `tetera-ext-python`, or names it in its manifest, as `manifest` gives it.
fn unneeded(scope: &Scope, manifest: impl Fn(&str) -> Option<String>) -> Option<String> {
    match scope {
        Scope::Workspace => None,
        Scope::Nothing => Some("no crate changed".to_string()),
        Scope::Packages(packages) => {
            let needs = |package: &String| {
                package == CRATE || manifest(package).is_some_and(|text| names(&text, CRATE))
            };
            if packages.iter().any(needs) {
                None
            } else {
                Some(format!(
                    "no changed crate's tests need them: none is {CRATE} or names it"
                ))
            }
        }
    }
}

/// The fixtures in the workspace at `root`: each folder of `tetera-ext-python`'s fixtures
/// with a `uv.lock`, by name.
fn fixtures(root: &Path) -> Vec<PathBuf> {
    let folder = FIXTURES
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    let mut fixtures: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("uv.lock").is_file())
        .collect();
    fixtures.sort();
    fixtures
}

/// Makes each fixture's environment in a folder of `made` named as the fixture is.
fn make(fixtures: &[PathBuf], made: &Path) -> Outcome {
    let path = env::var_os("PATH");
    let home = env::var_os("USERPROFILE");
    let Some(uv) = uv(path.as_deref(), home.as_deref(), Path::is_file) else {
        return Outcome::Failed(format!("uv isn't installed: {INSTALL}"));
    };
    for fixture in fixtures {
        let name = fixture.file_name().unwrap_or_default();
        let status = Command::new(&uv)
            .args(SYNC)
            .current_dir(fixture)
            .env("UV_PROJECT_ENVIRONMENT", made.join(name))
            .env_remove("VIRTUAL_ENV")
            .status();
        match status {
            Ok(status) if status.success() => {}
            Ok(status) => {
                return Outcome::Failed(format!(
                    "`uv {}` for the fixture {} ended with {status}; if `uv.lock` is behind \
                     `pyproject.toml`, run `uv lock` there",
                    SYNC.join(" "),
                    fixture.display()
                ));
            }
            Err(error) => return Outcome::Failed(format!("couldn't run uv: {error}; {INSTALL}")),
        }
    }
    let named: Vec<_> = fixtures
        .iter()
        .map(|fixture| fixture.file_name().unwrap_or_default().to_string_lossy())
        .collect();
    Outcome::Passed(format!("{} made: {}", fixtures.len(), named.join(", ")))
}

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
    fn the_fixtures_have_their_step_and_a_workspace_without_them_none() {
        let root = crate::workspace::root();
        for since in [None, Some("origin/main".to_string())] {
            let steps = environments(&root, since.clone());
            let names: Vec<String> = steps.into_iter().map(|s| s.name).collect();
            assert_eq!(names, [ENVIRONMENTS]);
            assert!(environments(Path::new("no-such-folder"), since).is_empty());
        }
        let fixtures = fixtures(&root);
        let named: Vec<_> = fixtures.iter().map(|f| f.file_name().unwrap()).collect();
        assert_eq!(named, ["nodes"]);
    }

    #[test]
    fn the_environments_are_skipped_when_no_changed_crates_tests_make_theirs_from_them() {
        let manifest = |package: &str| match package {
            "tetera-ext-host" => {
                Some("[dependencies]\ntetera-ext-python.workspace = true\n".into())
            }
            "tetera-server" => Some(
                "[target.'cfg(windows)'.dev-dependencies]\ntetera-ext-python.workspace = true\n"
                    .into(),
            ),
            "tetera-jpeg" => Some("[dependencies]\nserde.workspace = true\n".into()),
            _ => None,
        };
        let packages =
            |names: &[&str]| Scope::Packages(names.iter().map(|&name| name.to_owned()).collect());
        // The crate itself, one that names it, even as a target's, or the whole workspace.
        for needs in [
            packages(&["tetera-ext-python"]),
            packages(&["tetera-jpeg", "tetera-ext-host"]),
            packages(&["tetera-server"]),
            Scope::Workspace,
        ] {
            assert_eq!(unneeded(&needs, manifest), None, "{needs:?}");
        }
        assert_eq!(
            unneeded(&packages(&["tetera-jpeg", "xtask"]), manifest).as_deref(),
            Some("no changed crate's tests need them: none is tetera-ext-python or names it")
        );
        assert_eq!(
            unneeded(&Scope::Nothing, manifest).as_deref(),
            Some("no crate changed")
        );
    }

    #[test]
    fn a_fixtures_environment_is_made_as_its_extensions_would_be_but_online() {
        assert_eq!(&SYNC[..2], ["sync", "--frozen"]);
        for arg in [
            "--no-install-project",
            "--no-config",
            "only-system",
            "--no-python-downloads",
        ] {
            assert!(SYNC.contains(&arg), "{arg}");
        }
        assert!(!SYNC.contains(&"--offline"));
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
