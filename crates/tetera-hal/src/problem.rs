//! What is wrong with a setting, in one shape for every kind of device (ADR-0008, rule 3).
//!
//! Each device's capabilities check what it is set to with one function, which every
//! implementation of the kind uses: it names each problem with its setting, so that the app
//! can mark the field, and refuses them all at once, each said as `<setting>: <why>`, joined
//! by `; `, in one [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) error.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use tetera_core::{Error, Result};

/// One thing wrong with a setting: a camera's configuration, a stage's backlash, a light's
/// state or a turret's positions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// The setting, by its name in what was set: `exposure` in a
    /// [`CameraConfig`](crate::camera::CameraConfig), `x` in a
    /// [`Backlash`](crate::stage::Backlash), `level` in a
    /// [`LightState`](crate::illumination::LightState), and so on.
    pub setting: String,
    /// What is wrong with it.
    pub message: String,
}

impl Problem {
    /// What is wrong with `setting`.
    pub fn new(setting: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            setting: setting.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.setting, self.message)
    }
}

/// `Ok` if there are no `problems`; otherwise an
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) error naming each, as
/// `<setting>: <why>`, joined by `; `. Every device's check refuses so.
pub fn refuse(problems: &[Problem]) -> Result<()> {
    if problems.is_empty() {
        return Ok(());
    }
    let said: Vec<String> = problems.iter().map(Problem::to_string).collect();
    Err(Error::invalid_argument(said.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    #[test]
    fn problems_are_said_with_their_settings_and_refused_together() {
        assert_eq!(refuse(&[]).map_err(|e| e.kind()), Ok(()));
        let problems = [
            Problem::new("x", "inf µm isn't a length"),
            Problem::new("gain", "the camera has no gain; leave it out"),
        ];
        assert_eq!(problems[0].to_string(), "x: inf µm isn't a length");
        let err = refuse(&problems).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            err.message(),
            "x: inf µm isn't a length; gain: the camera has no gain; leave it out"
        );
    }

    #[test]
    fn a_problem_is_its_setting_and_its_message_in_json() {
        let problem = Problem::new("x", "inf µm isn't a length");
        let json = serde_json::to_string(&problem).unwrap();
        assert_eq!(json, r#"{"setting":"x","message":"inf µm isn't a length"}"#);
        assert_eq!(serde_json::from_str::<Problem>(&json).unwrap(), problem);
    }
}
