//! Thing and affordance names (ADR-0021).
//!
//! - **OpenFlexure's names, where the concept is the same,** as microscope's ADR-0007 put
//!   them: the Things `stage`, `camera`, `illumination` and `gallery`; affordances in snake
//!   case, as `position`, `move_absolute` and `settings_ui`.
//! - **A workflow's Thing is named by its ID,** so an autofocus workflow `autofocus`, or a
//!   scan `smart_scan`, is served where OpenFlexure serves its own.
//! - **The names the API crates' own Things are served under are given here, in one list,**
//!   [`GIVEN`], and no workflow may take one: [`workflow_name_problem`]. Nor may it take the
//!   root of a crate's routes, which its Thing would share: [`ROUTES`].
//! - **The server keeps some names for its own routes,** as teta-wot does: its
//!   [`RESERVED_THING_NAMES`], and the names a configuration file can't give
//!   ([`reserved`]). The Things are under [`API_PREFIX`](crate::API_PREFIX) and the app at the
//!   root (ADR-0015), so none is kept for the app's files.
//!
//! ```
//! use tetera_api_core::names;
//!
//! assert_eq!(names::thing_name_problem("smart_scan"), None);
//! assert!(names::thing_name_problem("docs").is_some());
//! let taken = names::workflow_name_problem("stage").unwrap();
//! assert!(taken.contains("tetera-api-devices"), "{taken}");
//! assert!(names::setting_name_problem("run").is_some());
//! ```

use teta_wot::affordance_name_problem;
use teta_wot::server::{RESERVED_CONFIG_THING_NAMES, RESERVED_THING_NAMES};

/// The stage (P1.17).
pub const STAGE: &str = "stage";
/// The camera (P1.17).
pub const CAMERA: &str = "camera";
/// The light (P1.17).
pub const ILLUMINATION: &str = "illumination";
/// The objective turret (P1.17).
pub const OBJECTIVE: &str = "objective";
/// The live image: its streams and the latest frame (P1.23).
pub const PREVIEW: &str = "preview";
/// The datasets and their cards (P1.19).
pub const GALLERY: &str = "gallery";
/// The host, its version and its compute backend (P1.18).
pub const SYSTEM: &str = "system";
/// Each device's health, the jobs running, and who holds the lock (P1.18).
pub const STATUS: &str = "status";
/// The settings kept per owner (P1.18).
pub const SETTINGS: &str = "settings";
/// The server's log (P1.18).
pub const LOGS: &str = "logs";
/// What each registry holds, and where it came from (P1.18; `tetera-api-ext`'s from M2's
/// kickoff, plan §4.4), and the packages installed (P2.14).
pub const EXTENSIONS: &str = "extensions";
/// Restarting the service, and rebooting or shutting down the PC (plan §4.4, P2.16).
pub const POWER: &str = "power";
/// The simulated instrument's controls (P1.25).
pub const SIMULATION: &str = "simulation";
/// The panels extensions add to the app (P1.09, [`crate::panels`]).
pub const PANELS: &str = "panels";

/// A name an API crate's own Thing is served under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given {
    /// The name.
    pub name: &'static str,
    /// The crate that serves it.
    pub by: &'static str,
}

const fn given(name: &'static str, by: &'static str) -> Given {
    Given { name, by }
}

/// Every name the API crates' own Things are served under, by crate, in the order the
/// server serves the crates (ADR-0015). A workflow can't take one, and a crate that serves a
/// new Thing adds its name here first.
pub const GIVEN: &[Given] = &[
    given(PANELS, "tetera-api-core"),
    given(STAGE, "tetera-api-devices"),
    given(CAMERA, "tetera-api-devices"),
    given(ILLUMINATION, "tetera-api-devices"),
    given(OBJECTIVE, "tetera-api-devices"),
    given(PREVIEW, "tetera-api-media"),
    given(GALLERY, "tetera-api-data"),
    given(SYSTEM, "tetera-api-system"),
    given(STATUS, "tetera-api-system"),
    given(SETTINGS, "tetera-api-system"),
    given(LOGS, "tetera-api-system"),
    given(POWER, "tetera-api-system"),
    given(EXTENSIONS, "tetera-api-ext"),
    given(SIMULATION, "tetera-api-sim"),
];

/// The crate whose own Thing is served as `name`, if one is.
pub fn given_by(name: &str) -> Option<&'static str> {
    GIVEN.iter().find(|g| g.name == name).map(|g| g.by)
}

/// The roots of the routes the API crates merge beside their Things, under the API's prefix,
/// where these aren't a Thing's own name: `captures`, tetera-api-data's datasets (P1.19), and
/// `mosaics`, tetera-api-media's live mosaics of the scans being written (P4.05). A
/// workflow's Thing of that name would answer some of their paths and share the rest, so
/// none may take one (P1.19's notes; M2's kickoff). A crate whose routes take a new root adds
/// it here first.
pub const ROUTES: &[Given] = &[
    given("captures", "tetera-api-data"),
    given("mosaics", "tetera-api-media"),
];

/// The names the server keeps for its own routes, which no Thing may have, as teta-wot
/// refuses them: its routes', and those a configuration file can't give.
pub fn reserved() -> impl Iterator<Item = &'static str> {
    (RESERVED_THING_NAMES.iter().copied()).chain(RESERVED_CONFIG_THING_NAMES.iter().copied())
}

/// Why `name` can't be a Thing's, if it can't: it is empty, has a character other than an
/// ASCII letter, digit, `-` or `_` (teta-wot's rule, so that it is one segment of a URL), or
/// is one the server keeps ([`reserved`]).
pub fn thing_name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("a Thing's name can't be empty".to_owned());
    }
    if !(name.chars()).all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Some(format!(
            "`{name}` can't be a Thing's name: it may have only ASCII letters, digits, `-` \
             and `_`"
        ));
    }
    if reserved().any(|kept| kept == name) {
        return Some(format!(
            "`{name}` can't be a Thing's name: the server keeps it for its own routes"
        ));
    }
    None
}

/// Why a workflow with the ID `id` can't be served as a Thing of that name, if it can't: it
/// isn't a Thing's name ([`thing_name_problem`]), or an API crate's own Thing has it
/// ([`GIVEN`]).
pub fn workflow_name_problem(id: &str) -> Option<String> {
    if let Some(problem) = thing_name_problem(id) {
        return Some(problem);
    }
    if let Some(by) = given_by(id) {
        return Some(format!("`{id}` is the name of {by}'s own Thing"));
    }
    (ROUTES.iter().find(|r| r.name == id))
        .map(|r| format!("`{id}` is the root of {}'s routes", r.by))
}

/// A workflow Thing's panel: what the app draws for it.
pub const SETTINGS_UI: &str = "settings_ui";
/// A workflow Thing's action that runs it as a job.
pub const RUN: &str = "run";

/// The affordances every workflow Thing has beside its settings, which no setting may be
/// named.
pub const WORKFLOW_AFFORDANCES: [&str; 2] = [SETTINGS_UI, RUN];

/// Paths under a Thing that teta-wot serves for the Thing as a whole (`readallproperties`
/// and its kin), which an affordance named alike would shadow.
pub const THING_PATHS: [&str; 3] = ["properties", "actions", "events"];

/// Why a setting named `name` can't be a property of its workflow's Thing, if it can't: it
/// isn't an affordance's name (teta-wot's [`affordance_name_problem`]), or it is one a
/// workflow Thing has already ([`WORKFLOW_AFFORDANCES`]), or a path of the Thing's own
/// ([`THING_PATHS`]).
pub fn setting_name_problem(name: &str) -> Option<String> {
    if let Some(problem) = affordance_name_problem(name) {
        return Some(problem);
    }
    if WORKFLOW_AFFORDANCES.contains(&name) {
        return Some(format!(
            "`{name}` can't be a setting's name: every workflow's Thing has an affordance of \
             that name"
        ));
    }
    if THING_PATHS.contains(&name) {
        return Some(format!(
            "`{name}` can't be a setting's name: teta-wot serves `/{{thing}}/{name}` for the \
             Thing as a whole"
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thing_takes_a_name_that_is_one_segment_of_a_url_and_not_the_servers() {
        for good in ["smart_scan", "autofocus", "stage", "camera-2", "Z9"] {
            assert_eq!(thing_name_problem(good), None, "{good}");
        }
        // The app's files are at the root, and the Things under the API's prefix.
        assert_eq!(thing_name_problem("assets"), None);
        assert!(thing_name_problem("").is_some());
        for bad in ["smart scan", "a/b", "über", "x.y"] {
            let problem = thing_name_problem(bad).unwrap();
            assert!(problem.contains("ASCII"), "{bad}: {problem}");
        }
        // teta-wot's routes, and a configuration file's own keys.
        for kept in ["things", "docs", "action_invocations", "cls"] {
            let problem = thing_name_problem(kept).unwrap();
            assert!(problem.contains("keeps it"), "{kept}: {problem}");
        }
    }

    #[test]
    fn every_name_given_is_a_things_and_given_once() {
        for (i, given) in GIVEN.iter().enumerate() {
            assert_eq!(thing_name_problem(given.name), None, "{given:?}");
            assert!(given.by.starts_with("tetera-api-"), "{given:?}");
            let again = GIVEN[i + 1..].iter().find(|g| g.name == given.name);
            assert_eq!(again, None, "{given:?}");
        }
        assert_eq!(given_by(STAGE), Some("tetera-api-devices"));
        assert_eq!(given_by("smart_scan"), None);
    }

    #[test]
    fn a_workflow_can_take_neither_the_servers_names_nor_another_crates() {
        assert_eq!(workflow_name_problem("smart_scan"), None);
        assert_eq!(workflow_name_problem("autofocus"), None);
        let taken = workflow_name_problem(GALLERY).unwrap();
        assert!(taken.contains("tetera-api-data"), "{taken}");
        let kept = workflow_name_problem("docs").unwrap();
        assert!(kept.contains("keeps it"), "{kept}");
        let routes = workflow_name_problem("captures").unwrap();
        assert_eq!(routes, "`captures` is the root of tetera-api-data's routes");
        let mosaics = workflow_name_problem("mosaics").unwrap();
        assert_eq!(
            mosaics,
            "`mosaics` is the root of tetera-api-media's routes"
        );
        // Each root is a Thing's name, and no crate's own Thing has it.
        for root in ROUTES {
            assert_eq!(thing_name_problem(root.name), None, "{root:?}");
            assert_eq!(given_by(root.name), None, "{root:?}");
        }
    }

    #[test]
    fn a_setting_can_take_neither_a_workflow_things_affordance_nor_its_paths() {
        assert_eq!(setting_name_problem("exposure_ms"), None);
        for taken in [SETTINGS_UI, RUN] {
            let problem = setting_name_problem(taken).unwrap();
            assert!(problem.contains("every workflow"), "{taken}: {problem}");
        }
        for path in THING_PATHS {
            let problem = setting_name_problem(path).unwrap();
            assert!(problem.contains("as a whole"), "{path}: {problem}");
        }
        // teta-wot's own rules: one segment of a URL, and not its WebSocket's.
        assert!(setting_name_problem("ws").is_some());
        assert!(setting_name_problem("a b").is_some());
        assert!(setting_name_problem("").is_some());
    }
}
