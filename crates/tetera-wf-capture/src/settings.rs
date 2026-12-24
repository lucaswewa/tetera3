//! The capture workflow's settings, version 1, and the checks the schema can't make.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::data::name::check_dataset_name;

/// The settings' version.
pub const VERSION: u32 = 1;

/// The most frames a burst takes.
pub const MOST_FRAMES: u32 = 1_000;

/// How a run of `capture` takes its frames, and what it calls them.
///
/// One frame is a capture; more, a burst of them, as fast as the camera gives them. The
/// flash is for a capture alone: a burst's frames would each need one of their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureSettings {
    /// How many frames to take: 1 is a capture, more a burst.
    #[schemars(range(min = 1, max = 1000))]
    pub frames: u32,
    /// What the dataset is called in the Gallery: if this is empty, it is named by when it
    /// was taken, in UTC.
    #[schemars(length(max = 64))]
    pub name: String,
    /// Whether the light flashes for the capture.
    pub flash: bool,
    /// The light's channel that flashes, such as `transmitted`: if this is empty, the first
    /// that can.
    pub flash_channel: String,
    /// How bright the flash is, from above 0 to 1 of the channel's fullest. A channel that
    /// can't be dimmed flashes at its fullest.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub flash_level: f64,
}

impl Default for CaptureSettings {
    /// One frame, named by its time, with no flash.
    fn default() -> Self {
        Self {
            frames: 1,
            name: String::new(),
            flash: false,
            flash_channel: String::new(),
            flash_level: 1.0,
        }
    }
}

impl CaptureSettings {
    /// Whether they are a burst's, of more than one frame.
    pub fn is_burst(&self) -> bool {
        self.frames > 1
    }

    /// Every problem the schema can't see, each as `<setting>: <why>`: a count of frames
    /// out of range, a name that can't be a dataset's, a flash level out of range, and a
    /// flash for a burst. Whether the instrument can flash is the run's to find out.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !(1..=MOST_FRAMES).contains(&self.frames) {
            out.push(format!("frames: 1 to {MOST_FRAMES}, not {}", self.frames));
        }
        if !self.name.is_empty()
            && let Err(e) = check_dataset_name(&self.name)
        {
            out.push(format!("name: {}", e.message()));
        }
        if !(self.flash_level.is_finite() && self.flash_level <= 1.0 && self.flash_level >= 0.0) {
            out.push(format!("flash_level: 0 to 1, not {}", self.flash_level));
        } else if self.flash && self.flash_level == 0.0 {
            out.push("flash_level: a flash at 0 lights nothing".to_owned());
        }
        if self.flash && self.is_burst() {
            out.push(format!(
                "flash: a burst can't flash, as each of its {} frames would need a flash of \
                 its own: turn the flash off, or take 1 frame",
                self.frames
            ));
        }
        out
    }

    /// Refuses them, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind)
    /// naming every problem joined by `; `, if they have any.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        Err(Error::invalid_argument(problems.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::ui::Settings;

    #[test]
    fn the_defaults_take_one_frame_with_no_flash_and_pass() {
        let defaults = CaptureSettings::default();
        assert_eq!((defaults.frames, defaults.flash), (1, false));
        assert!(!defaults.is_burst());
        defaults.check().unwrap();
    }

    #[test]
    fn each_problem_is_named_and_all_are_said_at_once() {
        let bad = CaptureSettings {
            frames: 0,
            name: " leading".to_owned(),
            flash: true,
            flash_level: 1.5,
            ..CaptureSettings::default()
        };
        let problems = bad.problems();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems[0].starts_with("frames: 1 to 1000, not 0"),
            "{problems:?}"
        );
        assert!(problems[1].starts_with("name: "), "{problems:?}");
        assert!(
            problems[2].starts_with("flash_level: 0 to 1"),
            "{problems:?}"
        );
        let e = bad.check().unwrap_err();
        assert_eq!(e.kind(), tetera_ext_api::core::ErrorKind::InvalidArgument);
        assert_eq!(e.message(), problems.join("; "));

        let too_many = CaptureSettings {
            frames: MOST_FRAMES + 1,
            ..CaptureSettings::default()
        };
        assert_eq!(too_many.problems(), ["frames: 1 to 1000, not 1001"]);
        let at_most = CaptureSettings {
            frames: MOST_FRAMES,
            ..CaptureSettings::default()
        };
        at_most.check().unwrap();
    }

    #[test]
    fn a_burst_cant_flash_and_a_flash_must_light_something() {
        let burst = CaptureSettings {
            frames: 10,
            flash: true,
            ..CaptureSettings::default()
        };
        let problems = burst.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("flash: a burst can't flash"),
            "{problems:?}"
        );
        let dark = CaptureSettings {
            flash: true,
            flash_level: 0.0,
            ..CaptureSettings::default()
        };
        assert_eq!(
            dark.problems(),
            ["flash_level: a flash at 0 lights nothing"]
        );
        // A level of 0 is a setting like any other while the flash is off.
        let off = CaptureSettings {
            flash_level: 0.0,
            ..CaptureSettings::default()
        };
        off.check().unwrap();
        let nan = CaptureSettings {
            flash_level: f64::NAN,
            ..CaptureSettings::default()
        };
        assert_eq!(nan.problems().len(), 1);
    }

    #[test]
    fn the_schema_holds_the_limits_the_check_holds() {
        let settings = Settings::typed::<CaptureSettings>(VERSION).unwrap();
        let schema = &settings.schema().schema;
        let frames = &schema["properties"]["frames"];
        assert_eq!(
            (frames["minimum"].as_u64(), frames["maximum"].as_u64()),
            (Some(1), Some(u64::from(MOST_FRAMES)))
        );
        let level = &schema["properties"]["flash_level"];
        assert_eq!(
            (level["minimum"].as_f64(), level["maximum"].as_f64()),
            (Some(0.0), Some(1.0))
        );
        assert_eq!(
            schema["properties"]["name"]["maxLength"].as_u64(),
            Some(tetera_ext_api::data::name::MAX_NAME as u64)
        );
        settings.check_migrations().unwrap();
        settings.check_schema().unwrap();
    }
}
