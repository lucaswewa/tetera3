//! What a run of `stitch` takes, and the panel that shows it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, Id, Result};
use tetera_ext_api::data::Dataset;
use tetera_ext_api::data::name::{MAX_NAME, check_dataset_name};
use tetera_ext_api::ui::Panel;
use tetera_ext_api::ui::panel::{Button, TextField, Toggle};

/// The settings' version.
pub const SETTINGS_VERSION: u32 = 1;

/// What is said after a scan's name, in its stitched image's name by default.
const STITCHED: &str = ", stitched";

/// What a run of `stitch` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StitchSettings {
    /// The scan to stitch, by its dataset's ID, as a card's action gives it; or a stitched
    /// image `stitch` made, whose scan is stitched again.
    pub dataset: Option<Id<Dataset>>,
    /// Whether each tile's place is refined by correlating it with its neighbours: on, as by
    /// default, or each tile left where the stage put it.
    pub correlation: bool,
    /// The stitched image's name: the scan's with ", stitched" after it, if none is given.
    pub name: Option<String>,
}

impl Default for StitchSettings {
    fn default() -> Self {
        Self {
            dataset: None,
            correlation: true,
            name: None,
        }
    }
}

impl StitchSettings {
    /// What is wrong with them, each as `<setting>: <why>`: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.dataset.is_none() {
            problems.push("dataset: none is given, so there is no scan to stitch".to_owned());
        }
        if let Some(name) = &self.name
            && let Err(e) = check_dataset_name(name)
        {
            problems.push(format!("name: {}", e.message()));
        }
        problems
    }

    /// Refused, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), saying
    /// what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        match self.problems().as_slice() {
            [] => Ok(()),
            problems => Err(Error::invalid_argument(problems.join("; "))),
        }
    }
}

/// The name of a stitched image of the scan `scan`, by default: the scan's with ", stitched"
/// after it, the scan's cut short, at a character, if both are longer than a dataset's name
/// may be.
pub fn stitched_name(scan: &str) -> String {
    let room = MAX_NAME - STITCHED.chars().count();
    let kept: String = scan.chars().take(room).collect();
    let kept = kept.trim();
    if kept.is_empty() {
        return "Stitched".to_owned();
    }
    format!("{kept}{STITCHED}")
}

/// How the app shows `stitch`'s settings.
pub(crate) fn panel() -> Panel {
    Panel::new(vec![
        TextField::new("dataset", "Scan").into(),
        Toggle::new("correlation", "Refine by correlation").into(),
        TextField::new("name", "Name")
            .max_length(MAX_NAME as u32)
            .into(),
        Button::new("run", "Stitch").into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_defaults_refine_by_correlation_and_need_a_scan() {
        let defaults = StitchSettings::default();
        assert!(defaults.correlation);
        let refused = defaults.check().unwrap_err();
        assert!(refused.message().starts_with("dataset:"), "{refused}");
        let given = StitchSettings {
            dataset: Some(Id::new()),
            ..StitchSettings::default()
        };
        assert!(given.check().is_ok());
        let named = StitchSettings {
            name: Some(" Leading".into()),
            ..given
        };
        assert!(named.check().unwrap_err().message().starts_with("name:"));
    }

    #[test]
    fn a_stitched_image_is_named_after_its_scan_within_a_names_length() {
        assert_eq!(stitched_name("Slide 4"), "Slide 4, stitched");
        let long = "a".repeat(70);
        let name = stitched_name(&long);
        assert_eq!(name.chars().count(), MAX_NAME);
        assert!(check_dataset_name(&name).is_ok());
        let spaced = format!("{} b", "a".repeat(53));
        assert!(check_dataset_name(&stitched_name(&spaced)).is_ok());
        assert_eq!(stitched_name("  "), "Stitched");
    }

    #[test]
    fn it_reads_a_card_actions_dataset_and_refuses_what_it_doesnt_know() {
        let id: Id<Dataset> = Id::new();
        let values = serde_json::json!({ "dataset": id.to_string() });
        let read: StitchSettings = serde_json::from_value(values).unwrap();
        assert_eq!(read.dataset, Some(id));
        assert!(read.correlation);
        let unknown = serde_json::json!({ "scan": id.to_string() });
        assert!(serde_json::from_value::<StitchSettings>(unknown).is_err());
    }
}
