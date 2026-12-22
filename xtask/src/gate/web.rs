//! The app's steps in `gate pr` (P0.03, ADR-0007): its lint and formatting, its type check, its
//! unit tests, and its end-to-end tests, which compare screenshots with their baselines and run
//! axe. Each is one of `web/package.json`'s scripts, run with npm in `web/`. A step that can't
//! run fails, saying what to run first.

use super::{Outcome, Step};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Each step's name, and what npm is asked to run.
const STEPS: [(&str, &[&str]); 4] = [
    ("the app's lint", &["run", "lint"]),
    ("the app's type check", &["run", "typecheck"]),
    ("the app's unit tests", &["test"]),
    // A missing baseline fails here, rather than being written.
    (
        "the app's end-to-end tests, screenshots and axe",
        &["run", "e2e", "--", "--update-snapshots=none"],
    ),
];

/// The app's steps; none where there is no app, a `web/package.json`.
pub fn steps(root: &Path) -> Vec<Step<'_>> {
    let web = root.join("web");
    if !web.join("package.json").is_file() {
        return Vec::new();
    }
    STEPS
        .iter()
        .map(|&(name, args)| {
            let web = web.clone();
            Step::new(name, move || run_npm(&web, args))
        })
        .collect()
}

fn run_npm(web: &Path, args: &[&str]) -> Outcome {
    if let Some(problem) = unready(web.join("node_modules").is_dir()) {
        return Outcome::Failed(problem);
    }
    match Command::new(npm()).args(args).current_dir(web).status() {
        Ok(status) if status.success() => Outcome::Passed(String::new()),
        Ok(status) => Outcome::Failed(failure(args, &status.to_string())),
        Err(error) => Outcome::Failed(format!(
            "couldn't run npm: {error}; install Node 24 or later, with npm"
        )),
    }
}

/// Why the app's steps can't run yet, if they can't.
fn unready(installed: bool) -> Option<String> {
    (!installed).then(|| {
        "web/node_modules is missing: run `npm ci` in web/, then \
         `npx playwright install --only-shell chromium` there for the end-to-end tests"
            .to_string()
    })
}

/// What a step that ran and failed says: the command, how it ended, and what may help.
fn failure(args: &[&str], ended: &str) -> String {
    let mut text = format!("`npm {}` ended with {ended}", args.join(" "));
    if args.get(1) == Some(&"e2e") {
        text.push_str(
            "; if Chromium is missing, run `npx playwright install --only-shell chromium` in \
             web/; if a change is meant to be seen, `npm run e2e:update` makes the baselines \
             again, to be looked at before they are committed",
        );
    }
    text
}

/// npm's command: on Windows a batch file, which `Command` finds only by its full name.
fn npm() -> PathBuf {
    PathBuf::from(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_no_steps_without_an_app() {
        assert!(steps(Path::new("no-such-folder")).is_empty());
    }

    #[test]
    fn the_app_has_its_four_steps_in_order() {
        let root = crate::workspace::root();
        let names: Vec<String> = steps(&root).into_iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "the app's lint",
                "the app's type check",
                "the app's unit tests",
                "the app's end-to-end tests, screenshots and axe",
            ]
        );
    }

    #[test]
    fn a_step_without_its_packages_says_what_to_run() {
        assert_eq!(unready(true), None);
        let problem = unready(false).unwrap();
        assert!(problem.contains("npm ci"), "{problem}");
        assert!(problem.contains("playwright install"), "{problem}");
    }

    #[test]
    fn a_failed_step_names_its_command_and_what_may_help() {
        assert_eq!(
            failure(&["run", "lint"], "exit code: 1"),
            "`npm run lint` ended with exit code: 1"
        );
        let e2e = failure(STEPS[3].1, "exit code: 1");
        assert!(
            e2e.starts_with("`npm run e2e -- --update-snapshots=none` ended with exit code: 1;")
        );
        assert!(e2e.contains("playwright install"), "{e2e}");
        assert!(e2e.contains("npm run e2e:update"), "{e2e}");
    }
}
