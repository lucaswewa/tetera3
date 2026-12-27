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
//!
//! **The Python extensions' tests** (P0.01, after P2.13), after the package's, in `gate pr`:
//! each Python extension in the workspace, a folder of a group in `extensions` with a
//! `pyproject.toml`, as the kit's `new` makes one, is tested as the package is, with uv in its
//! folder. The samples' locks pin what the package's does, so the package's run fills uv's
//! cache for them. So the gates test what `new` makes of each Python template, as they build
//! and test what it makes of the Rust one. Each is tested, even after one fails, and the step
//! names each that failed.

use super::{Outcome, Scope, Step, manifest_of, names, test_scope};
use crate::git;
use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// The step's name.
pub const NAME: &str = "the Python package's tests";

/// The step of the Python extensions' tests.
pub const EXTENSIONS: &str = "the Python extensions' tests";

/// The workspace's folder of extensions, with a folder for each group of them.
const EXTENSIONS_FOLDER: &str = "extensions";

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
    let Some(uv) = installed() else {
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

/// The package's step, and the Python extensions' after it, in the workspace at `root`: none
/// for a package, or extensions, that aren't there.
pub fn steps(root: &Path) -> Vec<Step<'_>> {
    let mut steps = Vec::new();
    let package = root.join("python").join("tetera_ext");
    if package.join("pyproject.toml").is_file() {
        steps.push(Step::new(NAME, move || run(&package)));
    }
    let extensions = extensions(root);
    if !extensions.is_empty() {
        steps.push(Step::new(EXTENSIONS, move || run_each(root, &extensions)));
    }
    steps
}

/// The Python extensions in the workspace at `root`: each folder of a group in `extensions`
/// with a `pyproject.toml`, sorted.
fn extensions(root: &Path) -> Vec<PathBuf> {
    let folders = |of: &Path| -> Vec<PathBuf> {
        (std::fs::read_dir(of).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect()
    };
    let mut extensions: Vec<PathBuf> = (folders(&root.join(EXTENSIONS_FOLDER)).iter())
        .flat_map(|group| folders(group))
        .filter(|folder| folder.join("pyproject.toml").is_file())
        .collect();
    extensions.sort();
    extensions
}

/// Runs the package's tests with uv.
fn run(package: &Path) -> Outcome {
    let Some(uv) = installed() else {
        return Outcome::Failed(format!("uv isn't installed: {INSTALL}"));
    };
    tested(&uv, package, "python/tetera_ext")
}

/// Runs each extension's tests with uv, in the workspace at `root`.
fn run_each(root: &Path, extensions: &[PathBuf]) -> Outcome {
    let Some(uv) = installed() else {
        return Outcome::Failed(format!("uv isn't installed: {INSTALL}"));
    };
    each(root, extensions, |folder, shown| tested(&uv, folder, shown))
}

/// What came of testing each of `extensions`, in the workspace at `root`, with `test`: every
/// one, even after one fails. The step passes only if they all passed, and names each that
/// didn't.
fn each(
    root: &Path,
    extensions: &[PathBuf],
    mut test: impl FnMut(&Path, &str) -> Outcome,
) -> Outcome {
    let mut failed = Vec::new();
    for folder in extensions {
        if let Outcome::Failed(why) = test(folder, &shown(root, folder)) {
            failed.push(why);
        }
    }
    if !failed.is_empty() {
        return Outcome::Failed(failed.join("; "));
    }
    let named: Vec<_> = (extensions.iter())
        .map(|folder| folder.file_name().unwrap_or_default().to_string_lossy())
        .collect();
    Outcome::Passed(format!("{} tested: {}", extensions.len(), named.join(", ")))
}

/// `folder`'s path in the workspace at `root`, with `/`, as a step's words name it.
fn shown(root: &Path, folder: &Path) -> String {
    let within = folder.strip_prefix(root).unwrap_or(folder);
    let parts: Vec<_> = (within.components())
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    parts.join("/")
}

/// uv, where it is installed.
fn installed() -> Option<PathBuf> {
    let path = env::var_os("PATH");
    let home = env::var_os("USERPROFILE");
    uv(path.as_deref(), home.as_deref(), Path::is_file)
}

/// Runs the tests of the Python project in `folder`, which the step's words call `shown`,
/// with `uv`.
fn tested(uv: &Path, folder: &Path, shown: &str) -> Outcome {
    let status = Command::new(uv)
        .args(ARGS)
        .current_dir(folder)
        // An environment that is active is another's, not the project's.
        .env_remove("VIRTUAL_ENV")
        .status();
    outcome(shown, status)
}

/// What came of uv's run in `shown`: the step passes only if the tests all passed.
fn outcome(shown: &str, status: io::Result<ExitStatus>) -> Outcome {
    match status {
        Ok(status) if status.success() => Outcome::Passed(String::new()),
        Ok(status) => Outcome::Failed(failure(shown, &status.to_string())),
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

/// What a run in `shown` that failed says: the command, how it ended, and what may help.
fn failure(shown: &str, ended: &str) -> String {
    format!(
        "`uv {}` in {shown} ended with {ended}; if Python 3.13 is missing, install it from \
         python.org; if `uv.lock` is behind `pyproject.toml`, run `uv lock` there",
        ARGS.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    use std::sync::atomic::{AtomicU64, Ordering};

    /// A new folder of the test's own in the temp folder, never one already there, removed as
    /// it goes.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            loop {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let dir = env::temp_dir().join(format!("xtask-python-{}-{n}", std::process::id()));
                match std::fs::create_dir(&dir) {
                    Ok(()) => return Self(dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => panic!("{}: {e}", dir.display()),
                }
            }
        }

        /// Makes an empty file at `path`, with `/`, and its folders.
        fn file(&self, path: &str) {
            let file = path
                .split('/')
                .fold(self.0.clone(), |at, part| at.join(part));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "").unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_package_and_the_python_extensions_have_their_steps() {
        let root = crate::workspace::root();
        let names: Vec<String> = steps(&root).into_iter().map(|s| s.name).collect();
        assert_eq!(names, [NAME, EXTENSIONS]);
        let found: Vec<_> = (extensions(&root).iter())
            .map(|folder| shown(&root, folder))
            .collect();
        assert_eq!(
            found,
            [
                "extensions/samples/py-spiral-scan",
                "extensions/samples/py-threshold"
            ]
        );
    }

    #[test]
    fn the_python_extensions_are_the_folders_of_a_group_with_a_pyproject() {
        let scratch = Scratch::new();
        for file in [
            "extensions/samples/py-b/pyproject.toml",
            "extensions/samples/ext-c/Cargo.toml",
            "extensions/samples/py-d/tests/test_d.py",
            "extensions/mine/py-a/pyproject.toml",
            "extensions/mine/py-a/tests/nested/pyproject.toml",
            "extensions/py-e/pyproject.toml",
            "extensions/README.md",
        ] {
            scratch.file(file);
        }
        let found: Vec<_> = (extensions(&scratch.0).iter())
            .map(|folder| shown(&scratch.0, folder))
            .collect();
        assert_eq!(found, ["extensions/mine/py-a", "extensions/samples/py-b"]);
        let names: Vec<String> = (steps(&scratch.0).into_iter()).map(|s| s.name).collect();
        assert_eq!(
            names,
            [EXTENSIONS],
            "the extensions' step, without the package's"
        );
    }

    #[test]
    fn each_extension_is_tested_though_one_fails_and_the_step_names_it() {
        let root = Path::new("workspace");
        let extensions: Vec<PathBuf> = (["py-a", "py-b", "py-c"].iter())
            .map(|name| root.join("extensions").join("samples").join(name))
            .collect();
        let mut tested = Vec::new();
        let failed = each(root, &extensions, |folder, shown| {
            tested.push(shown.to_string());
            if folder.ends_with("py-b") {
                Outcome::Failed(failure(shown, "exit code: 1"))
            } else {
                Outcome::Passed(String::new())
            }
        });
        assert_eq!(
            tested,
            [
                "extensions/samples/py-a",
                "extensions/samples/py-b",
                "extensions/samples/py-c"
            ]
        );
        assert!(
            matches!(&failed, Outcome::Failed(why) if why.starts_with(
                "`uv run --locked pytest` in extensions/samples/py-b ended with exit code: 1;"
            ) && !why.contains("py-a") && !why.contains("py-c")),
            "{failed:?}"
        );
        let passed = each(root, &extensions, |_, _| Outcome::Passed(String::new()));
        assert_eq!(passed, Outcome::Passed("3 tested: py-a, py-b, py-c".into()));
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
            outcome("python/tetera_ext", Ok(ExitStatus::from_raw(0))),
            Outcome::Passed(_)
        ));
        let failed = outcome("python/tetera_ext", Ok(ExitStatus::from_raw(1)));
        assert!(matches!(&failed, Outcome::Failed(why) if why.contains("ended with exit code: 1")));
        let missing = outcome(
            "python/tetera_ext",
            Err(io::Error::from(io::ErrorKind::NotFound)),
        );
        assert!(
            matches!(&missing, Outcome::Failed(why) if why.starts_with("couldn't run uv: ")
                && why.contains("Python 3.13"))
        );
    }

    #[test]
    fn a_failed_run_names_its_command_and_what_may_help() {
        let text = failure("python/tetera_ext", "exit code: 1");
        assert!(
            text.starts_with(
                "`uv run --locked pytest` in python/tetera_ext ended with exit code: 1;"
            ),
            "{text}"
        );
        let text = failure("extensions/samples/py-threshold", "exit code: 1");
        assert!(
            text.starts_with(
                "`uv run --locked pytest` in extensions/samples/py-threshold ended with exit \
                 code: 1;"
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
