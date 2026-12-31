//! What a workflow is, for the registry, the API and the app: its [`WorkflowDescriptor`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use tetera_core::{Error, Result};
use tetera_job_api::LockUse;
use tetera_ui_api::{AffordanceKind, OwnerId, Panel, SettingsSchema};

/// The longest a workflow's ID may be: it names a Thing, a job's kind, and, after
/// `workflow.`, the owner of its settings.
pub const MAX_ID: usize = 48;

/// What a workflow is for, as the app groups them.
///
/// A 1.x may add a category, for a new kind of workflow (ADR-0035), as 1.1.0 added
/// [`Process`](Category::Process) (ADR-0047). So a match outside this crate has an arm for one
/// it doesn't know:
///
/// ```
/// use tetera_workflow_api::Category;
///
/// fn said(category: Category) -> &'static str {
///     match category {
///         Category::Capture => "capture",
///         Category::Scan => "scan",
///         Category::Calibration => "calibration",
///         Category::Focus => "focus",
///         Category::Process => "process",
///         _ => "another kind",
///     }
/// }
/// assert_eq!(said(Category::Focus), "focus");
/// assert_eq!(said(Category::Process), "process");
/// ```
///
/// Without that arm, the match doesn't build:
///
/// ```compile_fail,E0004
/// # use tetera_workflow_api::Category;
/// # fn said(category: Category) -> &'static str {
/// match category {
///     Category::Capture => "capture",
///     Category::Scan => "scan",
///     Category::Calibration => "calibration",
///     Category::Focus => "focus",
/// }
/// # }
/// ```
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Category {
    /// Takes frames where the stage is: a capture, a burst.
    Capture,
    /// Moves the stage over the sample and takes frames on the way: a scan, a stack.
    Scan,
    /// Measures the instrument: the camera–stage mapping, the pixel size, the flat field.
    Calibration,
    /// Brings the sample into focus.
    Focus,
    /// Makes a dataset from others, such as a stitch of a scan's frames, or an analysis
    /// (since 1.1.0, ADR-0047).
    Process,
}

impl Category {
    /// Every category, in the order the app shows them: a slice, so that a 1.x can add one
    /// (ADR-0035), each one added last.
    pub const ALL: &'static [Category] = &[
        Category::Capture,
        Category::Scan,
        Category::Calibration,
        Category::Focus,
        Category::Process,
    ];

    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            Category::Capture => "capture",
            Category::Scan => "scan",
            Category::Calibration => "calibration",
            Category::Focus => "focus",
            Category::Process => "process",
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a workflow is: its ID, its name and blurb for people, its category, whether its run
/// holds the instrument lock, and its settings, with the panel the app edits them in.
///
/// The settings' schema is the one its [`Settings`](tetera_ui_api::Settings) reads them
/// by, as [`Workflow::settings`](crate::Workflow::settings) gives it; [`check`] holds them
/// to that.
///
/// [`check`]: crate::workflow::check
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct WorkflowDescriptor {
    /// Its ID, which no other workflow of any extension has: a lower-case letter, then
    /// lower-case letters, digits and `_`, as `capture` or `smart_scan`. It names its
    /// Thing, its jobs' kind, and the owner of its settings, [`WorkflowDescriptor::owner`].
    pub id: String,
    /// Its name, for people: "Smart scan".
    pub name: String,
    /// What it does, in a sentence or two, for the app.
    pub blurb: String,
    /// What it is for.
    pub category: Category,
    /// Whether its run holds the instrument lock: [`LockUse::Exclusive`] for one that moves,
    /// lights or captures, which is the default.
    pub lock: LockUse,
    /// Its settings: their version, their JSON Schema, and their defaults.
    pub settings: SettingsSchema,
    /// How the app shows its settings. Each property it binds of its own Thing is one of its
    /// settings, as its Thing has them as properties; anything else it shows, it shows from
    /// another Thing, named.
    pub panel: Panel,
}

impl WorkflowDescriptor {
    /// The workflow `id`, named `name`, for `category`, with `settings`: no blurb yet, an
    /// empty panel, holding the lock.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        category: Category,
        settings: SettingsSchema,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            blurb: String::new(),
            category,
            lock: LockUse::Exclusive,
            settings,
            panel: Panel::default(),
        }
    }

    /// The same, saying what it does.
    pub fn blurb(mut self, blurb: impl Into<String>) -> Self {
        self.blurb = blurb.into();
        self
    }

    /// The same, using the lock as `lock` says.
    pub fn lock(mut self, lock: LockUse) -> Self {
        self.lock = lock;
        self
    }

    /// The same, its settings shown in `panel`.
    pub fn panel(mut self, panel: Panel) -> Self {
        self.panel = panel;
        self
    }

    /// The owner its settings are kept for: `workflow.<id>`, so that no device's or panel's
    /// settings share its place. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) if
    /// its ID isn't one.
    pub fn owner(&self) -> Result<OwnerId> {
        check_id(&self.id)?;
        OwnerId::new(&format!("workflow.{}", self.id))
    }

    /// Everything wrong with it, each as `<field>: <why>`: an ID that isn't one, an empty
    /// name or blurb, the panel's problems, and each property the panel binds of its own
    /// Thing that isn't a setting.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Err(e) = check_id(&self.id) {
            out.push(format!("id: {}", e.message()));
        }
        if self.name.trim().is_empty() {
            out.push("name: it is empty".to_owned());
        }
        if self.blurb.trim().is_empty() {
            out.push("blurb: it is empty: say what the workflow does".to_owned());
        }
        for problem in self.panel.problems() {
            out.push(format!("panel: {problem}"));
        }
        let settings = self.settings.names();
        for affordance in self.panel.affordances() {
            let own = affordance.thing.is_none();
            let property = affordance.kind == AffordanceKind::Property;
            if own && property && !settings.contains(&affordance.name.as_str()) {
                out.push(format!(
                    "panel: it binds `{}`, which isn't one of the settings ({})",
                    affordance.name,
                    settings.join(", ")
                ));
            }
        }
        out
    }

    /// Refuses it, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), if it has any
    /// problem: the error names every one, joined by `; `.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "workflow `{}`: {}",
            self.id,
            problems.join("; ")
        )))
    }
}

/// Whether `id` may be a workflow's: a lower-case ASCII letter, then lower-case letters,
/// digits and `_`, at most [`MAX_ID`] long, as a Thing's name, a job's kind and an owner's
/// ID all allow. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) saying why not.
pub fn check_id(id: &str) -> Result<()> {
    let why = if id.is_empty() {
        Some("it is empty".to_owned())
    } else if id.len() > MAX_ID {
        Some(format!("it is longer than {MAX_ID} characters"))
    } else if !id.starts_with(|c: char| c.is_ascii_lowercase()) {
        Some("it starts with a lower-case letter".to_owned())
    } else {
        (id.chars())
            .find(|&c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
            .map(|c| format!("it has {c:?}: only lower-case letters, digits and `_`"))
    };
    match why {
        None => Ok(()),
        Some(why) => Err(Error::invalid_argument(format!(
            "`{id}` isn't a workflow's ID: {why}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;
    use tetera_core::ErrorKind;
    use tetera_ui_api::{Button, Number, Toggle};

    fn schema() -> SettingsSchema {
        let schema = json!({
            "type": "object",
            "properties": {"frames": {"type": "integer"}, "flash": {"type": "boolean"}}
        });
        SettingsSchema::new(1, schema, json!({"frames": 1, "flash": false})).unwrap()
    }

    fn burst() -> WorkflowDescriptor {
        WorkflowDescriptor::new("burst", "Burst", Category::Capture, schema())
            .blurb("Frames, one after another, as fast as the camera goes.")
            .panel(Panel::new(vec![
                Number::new("frames", "Frames").range(1.0, 100.0).into(),
                Toggle::new("flash", "Flash").into(),
                Button::new("run", "Capture").into(),
            ]))
    }

    #[test]
    fn a_whole_descriptor_passes_and_reads_back_from_its_json() {
        let burst = burst();
        burst.check().unwrap();
        assert_eq!(burst.owner().unwrap().as_str(), "workflow.burst");
        let json = serde_json::to_value(&burst).unwrap();
        assert_eq!(json["category"], "capture");
        assert_eq!(json["lock"], "exclusive");
        let back: WorkflowDescriptor = serde_json::from_value(json).unwrap();
        assert_eq!(back, burst);
    }

    #[test]
    fn every_category_is_its_name_and_process_came_last() {
        let names: Vec<_> = Category::ALL.iter().map(|c| c.name()).collect();
        assert_eq!(
            names,
            ["capture", "scan", "calibration", "focus", "process"]
        );
        for category in Category::ALL {
            let json = serde_json::to_value(category).unwrap();
            assert_eq!(json, category.name(), "{category}");
            assert_eq!(serde_json::from_value::<Category>(json).unwrap(), *category);
        }
    }

    #[test]
    fn every_problem_is_named_at_once() {
        let mut bad = burst();
        bad.id = "Burst!".into();
        bad.name = " ".into();
        bad.blurb = String::new();
        bad.panel = Panel::new(vec![
            Number::new("frame_count", "Frames").into(),
            Toggle::new("flash", "").into(),
        ]);
        let e = bad.check().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let message = e.message();
        for part in [
            "workflow `Burst!`: id: `Burst!` isn't a workflow's ID: it starts with a lower-case letter",
            "; name: it is empty",
            "; blurb: it is empty",
            "; panel: /elements/1",
            "; panel: it binds `frame_count`, which isn't one of the settings (flash, frames)",
        ] {
            assert!(message.contains(part), "{part:?} in {message:?}");
        }
    }

    #[test]
    fn a_panel_may_bind_another_things_properties() {
        let mut burst = burst();
        burst.panel = Panel::new(vec![
            Number::new(tetera_ui_api::Binding::of("camera", "exposure"), "Exposure").into(),
        ]);
        burst.check().unwrap();
    }

    #[test]
    fn ids_are_refused_for_what_they_are() {
        for (id, why) in [
            ("", "it is empty"),
            ("9lives", "it starts with a lower-case letter"),
            ("smart-scan", "it has '-'"),
            ("smart.scan", "it has '.'"),
            ("Scan", "it starts with a lower-case letter"),
        ] {
            let e = check_id(id).unwrap_err();
            assert!(e.message().contains(why), "{id:?}: {e}");
        }
        let long = "a".repeat(MAX_ID + 1);
        assert!(check_id(&long).unwrap_err().message().contains("longer"));
        check_id(&"a".repeat(MAX_ID)).unwrap();
    }

    proptest! {
        #[test]
        fn every_id_that_passes_is_an_owner_and_a_jobs_kind(id in "[a-z][a-z0-9_]{0,47}") {
            check_id(&id).unwrap();
            let d = WorkflowDescriptor::new(id.clone(), "X", Category::Scan, schema());
            prop_assert!(d.owner().is_ok());
            let spec = tetera_job_api::JobSpec::new(id, "X", "app", LockUse::Exclusive);
            prop_assert!(spec.problems().is_empty(), "{:?}", spec.problems());
        }

        #[test]
        fn every_id_that_fails_says_why(id in "\\PC{0,60}") {
            if let Err(e) = check_id(&id) {
                prop_assert!(e.message().contains(": it "), "{e}");
            }
        }
    }
}
