//! The gates (plan §6.4): `gate quick` before each commit, and `gate pr` before each pull
//! request. Every step runs, even after one fails, so the summary is whole. Each result goes
//! to the terminal and to `target/gates/<time>-<gate>/summary.md`, to paste into a pull
//! request.

pub mod libraries;
pub mod python;
pub mod web;

use crate::{Findings, Options, clock, count, git, layers, owners, stamp, workspace};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// How a step ended, with a word on what it saw.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// It passed.
    Passed(String),
    /// It failed, and why.
    Failed(String),
    /// It didn't apply, and why.
    Skipped(String),
}

/// One step of a gate.
pub struct Step<'a> {
    name: String,
    run: Box<dyn FnOnce() -> Outcome + 'a>,
}

impl<'a> Step<'a> {
    /// A step that runs `run`.
    pub fn new(name: impl Into<String>, run: impl FnOnce() -> Outcome + 'a) -> Self {
        Step {
            name: name.into(),
            run: Box::new(run),
        }
    }

    /// A step that runs `cargo` with `args` in the workspace's root.
    pub fn cargo(name: &str, root: &'a Path, args: &[&str]) -> Self {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        Step::new(name, move || run_cargo(root, &args))
    }

    /// A step that runs one of the workspace's checks.
    fn check(name: &str, check: impl FnOnce() -> Result<Findings, String> + 'a) -> Self {
        Step::new(name, move || match check() {
            Ok(findings) if findings.skipped => Outcome::Skipped(findings.summary),
            Ok(findings) if findings.problems.is_empty() => Outcome::Passed(findings.summary),
            Ok(findings) => {
                for problem in &findings.problems {
                    println!("  {problem}");
                }
                Outcome::Failed(count(findings.problems.len(), "problem"))
            }
            Err(error) => Outcome::Failed(error),
        })
    }
}

/// Runs the gate `which`, `quick` or `pr`.
pub fn run(root: &Path, which: &str, options: &Options) -> Result<ExitCode, String> {
    let steps = match which {
        "quick" => quick(root, options),
        "pr" => pr(root, options),
        other => return Err(format!("there is no gate `{other}`: say quick or pr")),
    };
    execute(root, which, steps)
}

fn shared<'a>(root: &'a Path) -> Vec<Step<'a>> {
    vec![
        Step::cargo("formatting", root, &["fmt", "--all", "--check"]),
        Step::cargo(
            "clippy",
            root,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        Step::check("layers", move || layers::check_workspace(root)),
        Step::check("clock", move || clock::check_workspace(root)),
    ]
}

fn quick<'a>(root: &'a Path, options: &Options) -> Vec<Step<'a>> {
    let mut steps = shared(root);
    // Before the tests, which load them (P2.10).
    steps.push(libraries::step(root));
    // Before the tests, which make theirs offline from what these leave in uv's cache, unless
    // no changed crate's tests need them (P2.11b).
    steps.extend(python::environments(root, Some(options.base.clone())));
    let base = options.base.clone();
    steps.push(Step::new("tests of the changed crates", move || {
        let scope = match git::changed_files(root, &base) {
            Ok(files) => test_scope(&files, |dir| root.join(dir).join("Cargo.toml").is_file()),
            Err(error) => {
                println!("  {error}; testing the whole workspace");
                Scope::Workspace
            }
        };
        match scope {
            Scope::Workspace => run_cargo(root, &strings(&["test", "--workspace"])),
            Scope::Nothing => Outcome::Skipped("no crate changed".to_string()),
            Scope::Packages(packages) => {
                // The kit starts the server the workspace has built, and `cargo test -p`
                // builds no server: built first, the kit's tests find this one, not none or
                // an older one (P1.16's notes).
                if uses_the_kit(&packages, |package| manifest_of(root, package)) {
                    println!("  building {SERVER} first, as the test kit starts it");
                    if let Outcome::Failed(why) =
                        run_cargo(root, &strings(&["build", "-p", SERVER]))
                    {
                        return Outcome::Failed(why);
                    }
                }
                let mut args = vec!["test".to_string()];
                for package in packages {
                    args.extend(["-p".to_string(), package]);
                }
                run_cargo(root, &args)
            }
        }
    }));
    steps
}

/// The server's package, which the test kit starts.
const SERVER: &str = "tetera-server";

/// The test kit's package (P1.16).
const KIT: &str = "tetera-testkit";

/// Whether the tests of `packages` start a server through the test kit: the kit's own, or
/// those of a package whose manifest, as `manifest` gives it, names the kit.
fn uses_the_kit(packages: &[String], manifest: impl Fn(&str) -> Option<String>) -> bool {
    packages
        .iter()
        .any(|package| package == KIT || manifest(package).is_some_and(|text| names(&text, KIT)))
}

/// Whether `manifest` names `dependency` among its dependencies, dev-dependencies or build
/// dependencies, or among its targets'.
fn names(manifest: &str, dependency: &str) -> bool {
    let Ok(table) = manifest.parse::<toml::Table>() else {
        return false;
    };
    let named_in = |table: &toml::Table| {
        ["dependencies", "dev-dependencies", "build-dependencies"]
            .iter()
            .any(|kind| {
                table
                    .get(*kind)
                    .and_then(|deps| deps.as_table())
                    .is_some_and(|deps| deps.contains_key(dependency))
            })
    };
    named_in(&table)
        || table
            .get("target")
            .and_then(|targets| targets.as_table())
            .is_some_and(|targets| {
                targets
                    .values()
                    .filter_map(|target| target.as_table())
                    .any(named_in)
            })
}

/// The manifest of the workspace's member `package`, found by its folder's name.
fn manifest_of(root: &Path, package: &str) -> Option<String> {
    workspace::members(root)
        .ok()?
        .into_iter()
        .find(|member| {
            Path::new(&member.dir)
                .file_name()
                .and_then(|name| name.to_str())
                == Some(package)
        })
        .map(|member| member.manifest)
}

fn pr<'a>(root: &'a Path, options: &Options) -> Vec<Step<'a>> {
    let mut steps = shared(root);
    let options = options.clone();
    steps.push(Step::check("ownership", move || {
        owners::check_branch(root, &options)
    }));
    // Before the tests, which load them (P2.10).
    steps.push(libraries::step(root));
    // Before the tests, which make theirs offline from what these leave in uv's cache (P2.11b).
    steps.extend(python::environments(root, None));
    steps.push(Step::cargo("tests", root, &["test", "--workspace"]));
    steps.push(Step::new("the server with the samples", move || {
        samples(root)
    }));
    // The Python package's own checks (P2.11).
    steps.extend(python::steps(root));
    steps.push(Step::new("licences and advisories", move || {
        let installed = Command::new(cargo())
            .args(["deny", "--version"])
            .current_dir(root)
            .output()
            .is_ok_and(|output| output.status.success());
        if installed {
            run_cargo(root, &strings(&["deny", "check"]))
        } else {
            Outcome::Failed(
                "cargo-deny isn't installed: run `cargo install cargo-deny --locked`".to_string(),
            )
        }
    }));
    let app = web::steps(root);
    if app.is_empty() {
        steps.push(Step::new("the app", || {
            Outcome::Skipped("no app yet: P0.03 adds its steps".to_string())
        }));
    } else {
        // The app's types come from the server's OpenAPI document, which its checks read
        // (P1.00, ADR-0015).
        steps.push(Step::new("the app's generated types", move || {
            generate_types(&root.join("web"))
        }));
        steps.extend(app);
    }
    steps
}

/// What the server's `samples` feature builds: the sample extensions (P1.29) installed with
/// the rest. The workspace's own steps build the server without them, so this step runs its
/// clippy and its tests with them, and a sample can't break the server unseen. Then it builds
/// `tetera-server-samples`, the binary with them, which the app's end-to-end tests start where
/// a test asks for the samples (P1.30). The tests build the plain `tetera-server` with the
/// samples too; `npm run gen`, in a step after this one, builds it again without them, before
/// the app's end-to-end tests start it.
const SAMPLES: [&[&str]; 3] = [
    &[
        "clippy",
        "-p",
        "tetera-server",
        "--features",
        "samples",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ],
    &["test", "-p", "tetera-server", "--features", "samples"],
    &[
        "build",
        "-p",
        "tetera-server",
        "--features",
        "samples",
        "--bin",
        "tetera-server-samples",
    ],
];

/// Runs [`SAMPLES`]' commands, each even when one before it failed.
fn samples(root: &Path) -> Outcome {
    let outcomes: Vec<Outcome> = (SAMPLES.iter())
        .map(|args| run_cargo(root, &strings(args)))
        .collect();
    verdict(outcomes)
}

/// The outcome of a step that ran several commands: failed, saying each why, if any failed.
fn verdict(outcomes: Vec<Outcome>) -> Outcome {
    let failed: Vec<String> = (outcomes.into_iter())
        .filter_map(|outcome| match outcome {
            Outcome::Failed(why) => Some(why),
            _ => None,
        })
        .collect();
    if failed.is_empty() {
        Outcome::Passed(String::new())
    } else {
        Outcome::Failed(failed.join("; "))
    }
}

/// Runs `npm run gen` in the app's folder, `web`: the server writes its OpenAPI document,
/// and the app's types are made from it, in `web/src/api/generated`.
fn generate_types(web: &Path) -> Outcome {
    if !web.join("node_modules").is_dir() {
        return Outcome::Failed("web/node_modules is missing: run `npm ci` in web/".to_string());
    }
    // On Windows npm is a batch file, which `Command` finds only by its full name.
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    match Command::new(npm)
        .args(["run", "gen"])
        .current_dir(web)
        .status()
    {
        Ok(status) if status.success() => Outcome::Passed(String::new()),
        Ok(status) => Outcome::Failed(format!("`npm run gen` ended with {status}")),
        Err(error) => Outcome::Failed(format!(
            "couldn't run npm: {error}; install Node 24 or later, with npm"
        )),
    }
}

/// Which crates' tests a change calls for.
#[derive(Debug, PartialEq)]
enum Scope {
    /// A file every crate builds with changed.
    Workspace,
    /// These crates changed.
    Packages(Vec<String>),
    /// No crate changed.
    Nothing,
}

fn test_scope(files: &[String], exists: impl Fn(&str) -> bool) -> Scope {
    const SHARED: [&str; 4] = [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
    ];
    let mut packages = BTreeSet::new();
    for file in files {
        if SHARED.contains(&file.as_str()) {
            return Scope::Workspace;
        }
        if let Some((folder, _)) = file
            .strip_prefix("crates/")
            .and_then(|rest| rest.split_once('/'))
        {
            // A crate's folder is named after it (the layer check makes sure). A crate
            // deleted on the branch has nothing left to test.
            if exists(&format!("crates/{folder}")) {
                packages.insert(folder.to_string());
            }
        } else if let Some((group, folder)) = extension_folder(file) {
            // So is an extension's, in `extensions/<group>/<crate>`.
            if exists(&format!("extensions/{group}/{folder}")) {
                packages.insert(folder.to_string());
            }
        } else if file.starts_with("configs/") || file.starts_with("packaging/") {
            // The server's tests read the configurations, and run the service's packaging
            // as dry runs (P2.15).
            if exists("crates/tetera-server") {
                packages.insert("tetera-server".to_string());
            }
        } else if file.starts_with("xtask/") {
            packages.insert("xtask".to_string());
        }
    }
    if packages.is_empty() {
        Scope::Nothing
    } else {
        Scope::Packages(packages.into_iter().collect())
    }
}

/// The group and folder of the extension `file` is in, if it is in one:
/// `extensions/<group>/<folder>/...`.
fn extension_folder(file: &str) -> Option<(&str, &str)> {
    let (group, rest) = file.strip_prefix("extensions/")?.split_once('/')?;
    let (folder, _) = rest.split_once('/')?;
    Some((group, folder))
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn run_cargo(root: &Path, args: &[String]) -> Outcome {
    match Command::new(cargo()).args(args).current_dir(root).status() {
        Ok(status) if status.success() => Outcome::Passed(String::new()),
        Ok(status) => Outcome::Failed(format!("`cargo {}` ended with {status}", args.join(" "))),
        Err(error) => Outcome::Failed(format!("couldn't run cargo: {error}")),
    }
}

fn execute(root: &Path, gate: &str, steps: Vec<Step<'_>>) -> Result<ExitCode, String> {
    let started = Instant::now();
    let mut results = Vec::new();
    for step in steps {
        println!("\n── gate {gate}: {} ──", step.name);
        let step_started = Instant::now();
        let outcome = (step.run)();
        println!("   {}", describe(&outcome));
        results.push((step.name, outcome, step_started.elapsed()));
    }
    let branch = git::branch(root).unwrap_or_else(|_| "?".to_string());
    let head = git::head(root).unwrap_or_else(|_| "?".to_string());
    let summary = summary(gate, &branch, &head, &results, started.elapsed());
    let folder = root
        .join("target")
        .join("gates")
        .join(format!("{}-{gate}", stamp::now()));
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(folder.join("summary.md"), &summary))
        .map_err(|e| format!("couldn't write the summary in {}: {e}", folder.display()))?;
    println!(
        "\n{summary}\nSummary: {}",
        folder.join("summary.md").display()
    );
    let failed = results
        .iter()
        .any(|(_, outcome, _)| matches!(outcome, Outcome::Failed(_)));
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn describe(outcome: &Outcome) -> String {
    let (word, detail) = match outcome {
        Outcome::Passed(detail) => ("Passed", detail),
        Outcome::Failed(detail) => ("Failed", detail),
        Outcome::Skipped(detail) => ("Skipped", detail),
    };
    if detail.is_empty() {
        word.to_string()
    } else {
        format!("{word}: {detail}")
    }
}

fn summary(
    gate: &str,
    branch: &str,
    head: &str,
    results: &[(String, Outcome, Duration)],
    total: Duration,
) -> String {
    let mut text = format!(
        "## `cargo xtask gate {gate}`\n\nOn `{branch}` at `{head}`.\n\n| Step | Result | Time |\n|---|---|---|\n"
    );
    for (name, outcome, took) in results {
        let result = describe(outcome).replace('|', "\\|");
        text.push_str(&format!("| {name} | {result} | {} |\n", duration(*took)));
    }
    let failed = results
        .iter()
        .filter(|(_, o, _)| matches!(o, Outcome::Failed(_)))
        .count();
    let skipped = results
        .iter()
        .filter(|(_, o, _)| matches!(o, Outcome::Skipped(_)))
        .count();
    let verdict = if failed == 0 { "Passed" } else { "Failed" };
    text.push_str(&format!(
        "\n**{verdict}** in {}: {}, {failed} failed, {skipped} skipped.\n",
        duration(total),
        count(results.len(), "step")
    ));
    text
}

fn duration(took: Duration) -> String {
    let seconds = took.as_secs_f64();
    if seconds < 60.0 {
        format!("{seconds:.1} s")
    } else {
        let whole = took.as_secs();
        format!("{} min {} s", whole / 60, whole % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<String> {
        strings(paths)
    }

    #[test]
    fn the_server_is_built_first_for_the_kit_and_the_crates_that_name_it() {
        let manifest = |package: &str| {
            let text = match package {
                "tetera-api-data" => "[dev-dependencies]\ntetera-testkit.workspace = true\n",
                "tetera-hal" => "[dependencies]\ntetera-core.workspace = true\n",
                "ext-scan" => "[target.'cfg(windows)'.dev-dependencies]\ntetera-testkit = \"0\"\n",
                "broken" => "[dev-dependencies\ntetera-testkit = \"0\"\n",
                _ => return None,
            };
            Some(text.to_string())
        };
        assert!(uses_the_kit(&strings(&["tetera-testkit"]), manifest));
        assert!(uses_the_kit(
            &strings(&["tetera-hal", "tetera-api-data"]),
            manifest
        ));
        assert!(uses_the_kit(&strings(&["ext-scan"]), manifest));
        assert!(!uses_the_kit(&strings(&["tetera-hal"]), manifest));
        assert!(!uses_the_kit(
            &strings(&["xtask", "unknown", "broken"]),
            manifest
        ));
    }

    #[test]
    fn a_members_manifest_is_found_by_its_folders_name() {
        let root = workspace::root();
        let kit = manifest_of(&root, "tetera-testkit").expect("the kit is a member");
        assert!(kit.contains("name = \"tetera-testkit\""), "{kit}");
        assert_eq!(manifest_of(&root, "no-such-crate"), None);
    }

    #[test]
    fn changed_crates_are_tested_once_each() {
        let changed = files(&[
            "crates/tetera-hal/src/lib.rs",
            "crates/tetera-hal/Cargo.toml",
            "crates/tetera-core/src/frame.rs",
            "xtask/src/main.rs",
            "docs/plan.md",
        ]);
        let scope = test_scope(&changed, |_| true);
        assert_eq!(
            scope,
            Scope::Packages(strings(&["tetera-core", "tetera-hal", "xtask"]))
        );
    }

    #[test]
    fn a_shared_file_tests_the_workspace() {
        let changed = files(&["crates/tetera-hal/src/lib.rs", "Cargo.lock"]);
        assert_eq!(test_scope(&changed, |_| true), Scope::Workspace);
    }

    #[test]
    fn documents_alone_test_nothing() {
        assert_eq!(
            test_scope(&files(&["docs/plan.md", "CLAUDE.md"]), |_| true),
            Scope::Nothing
        );
    }

    #[test]
    fn a_changed_extension_is_tested_by_its_folder() {
        let changed = files(&[
            "extensions/samples/ext-invert/src/lib.rs",
            "extensions/samples/ext-invert/Cargo.toml",
            "extensions/samples/ext-spiral-scan/tests/scan.rs",
            "extensions/README.md",
            "extensions/samples/README.md",
        ]);
        assert_eq!(
            test_scope(&changed, |_| true),
            Scope::Packages(strings(&["ext-invert", "ext-spiral-scan"]))
        );
        let gone = files(&["extensions/samples/ext-gone/src/lib.rs"]);
        assert_eq!(test_scope(&gone, |_| false), Scope::Nothing);
    }

    #[test]
    fn a_changed_configuration_tests_the_server() {
        let changed = files(&["configs/simulated.toml"]);
        assert_eq!(
            test_scope(&changed, |_| true),
            Scope::Packages(strings(&["tetera-server"]))
        );
        assert_eq!(test_scope(&changed, |_| false), Scope::Nothing);
    }

    #[test]
    fn the_changed_packaging_tests_the_server() {
        let changed = files(&["packaging/install.ps1", "packaging/tetera.toml"]);
        assert_eq!(
            test_scope(&changed, |_| true),
            Scope::Packages(strings(&["tetera-server"]))
        );
        assert_eq!(test_scope(&changed, |_| false), Scope::Nothing);
    }

    #[test]
    fn the_apps_types_are_made_before_its_checks_and_say_what_to_run_first() {
        let root = crate::workspace::root();
        let names: Vec<String> = pr(&root, &Options::parse(&[]).unwrap())
            .into_iter()
            .map(|s| s.name)
            .collect();
        let made = names.iter().position(|n| n == "the app's generated types");
        let lint = names.iter().position(|n| n == "the app's lint");
        assert!(made.is_some() && made < lint, "{names:#?}");
        assert_eq!(
            generate_types(Path::new("no-such-folder")),
            Outcome::Failed("web/node_modules is missing: run `npm ci` in web/".to_string())
        );
    }

    #[test]
    fn the_server_is_built_with_the_samples_after_the_workspaces_tests() {
        let root = crate::workspace::root();
        let names: Vec<String> = pr(&root, &Options::parse(&[]).unwrap())
            .into_iter()
            .map(|s| s.name)
            .collect();
        let tests = names.iter().position(|n| n == "tests");
        let samples = names
            .iter()
            .position(|n| n == "the server with the samples");
        assert!(
            tests.is_some() && samples == tests.map(|t| t + 1),
            "{names:#?}"
        );
        // `npm run gen` builds the plain server again, which this step's tests built with the
        // samples, before the app's end-to-end tests start it.
        let made = names.iter().position(|n| n == "the app's generated types");
        let e2e = names
            .iter()
            .position(|n| n.starts_with("the app's end-to-end tests"));
        assert!(samples < made && made < e2e, "{names:#?}");
        for args in SAMPLES {
            let at = args.iter().position(|a| *a == "--features").unwrap();
            assert_eq!(args[at + 1], "samples", "{args:?}");
            assert!(
                args.windows(2).any(|w| w == ["-p", "tetera-server"]),
                "{args:?}"
            );
        }
        assert_eq!(
            (SAMPLES[0][0], SAMPLES[1][0], SAMPLES[2][0]),
            ("clippy", "test", "build")
        );
        assert!(SAMPLES[0].ends_with(&["--", "-D", "warnings"]));
        assert!(SAMPLES[2].ends_with(&["--bin", "tetera-server-samples"]));
    }

    #[test]
    fn what_the_tests_load_is_made_before_them_and_the_python_package_is_checked_in_pr_alone() {
        let root = crate::workspace::root();
        let options = Options::parse(&[]).unwrap();
        let named =
            |steps: Vec<Step>| -> Vec<String> { steps.into_iter().map(|s| s.name).collect() };
        // Whether `step` comes before `tests` in `steps`.
        let before = |steps: &[String], step: &str, tests: &str| {
            let made = steps.iter().position(|n| n == step);
            made.is_some() && made < steps.iter().position(|n| n == tests)
        };
        let quick = named(quick(&root, &options));
        let tests = "tests of the changed crates";
        assert!(before(&quick, libraries::NAME, tests), "{quick:#?}");
        assert!(before(&quick, python::ENVIRONMENTS, tests), "{quick:#?}");
        let pr = named(pr(&root, &options));
        assert!(before(&pr, libraries::NAME, "tests"), "{pr:#?}");
        assert!(before(&pr, python::ENVIRONMENTS, "tests"), "{pr:#?}");
        assert!(pr.iter().any(|n| n == python::NAME), "{pr:#?}");
        assert!(!quick.iter().any(|n| n == python::NAME), "{quick:#?}");
    }

    #[test]
    fn a_step_of_several_commands_fails_if_any_failed_saying_each_why() {
        let passed = || Outcome::Passed(String::new());
        assert_eq!(verdict(vec![passed(), passed()]), passed());
        let failed = verdict(vec![
            Outcome::Failed("clippy".to_string()),
            passed(),
            Outcome::Failed("tests".to_string()),
        ]);
        assert_eq!(failed, Outcome::Failed("clippy; tests".to_string()));
    }

    #[test]
    fn a_deleted_crate_has_nothing_to_test() {
        let changed = files(&["crates/tetera-gone/src/lib.rs"]);
        assert_eq!(test_scope(&changed, |_| false), Scope::Nothing);
    }

    #[test]
    fn the_summary_tables_every_step_and_the_verdict() {
        let results = vec![
            (
                "formatting".to_string(),
                Outcome::Passed(String::new()),
                Duration::from_millis(1_250),
            ),
            (
                "layers".to_string(),
                Outcome::Failed("2 problems | more".to_string()),
                Duration::from_millis(40),
            ),
            (
                "the app".to_string(),
                Outcome::Skipped("no app yet".to_string()),
                Duration::ZERO,
            ),
        ];
        let text = summary(
            "pr",
            "p/0.08-hal",
            "abc1234",
            &results,
            Duration::from_secs(151),
        );
        assert!(text.contains("On `p/0.08-hal` at `abc1234`."));
        assert!(text.contains("| formatting | Passed | 1.2 s |"));
        assert!(text.contains("| layers | Failed: 2 problems \\| more | 0.0 s |"));
        assert!(text.contains("| the app | Skipped: no app yet | 0.0 s |"));
        assert!(text.contains("**Failed** in 2 min 31 s: 3 steps, 1 failed, 1 skipped."));
    }

    #[test]
    fn a_check_with_problems_fails_and_one_that_doesnt_apply_is_skipped() {
        let failing = Step::check("x", || {
            Ok(Findings::new("1 crate", vec!["bad".to_string()]))
        });
        assert_eq!((failing.run)(), Outcome::Failed("1 problem".to_string()));
        let skipped = Step::check("y", || Ok(Findings::skipped("not a phase's branch")));
        assert_eq!(
            (skipped.run)(),
            Outcome::Skipped("not a phase's branch".to_string())
        );
        let passing = Step::check("z", || Ok(Findings::new("3 crates", Vec::new())));
        assert_eq!((passing.run)(), Outcome::Passed("3 crates".to_string()));
    }
}
