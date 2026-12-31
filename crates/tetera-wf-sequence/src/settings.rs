//! The sequence workflow's settings, version 1, and the checks the schema can't make.

use crate::schedule::Schedule;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::data::name::check_dataset_name;

/// The settings' version.
pub const VERSION: u32 = 1;

/// The shortest interval, s.
pub const LEAST_INTERVAL_S: f64 = 0.5;

/// The longest interval, s: a day.
pub const MOST_INTERVAL_S: f64 = 86_400.0;

/// The longest duration, s: a week.
pub const MOST_DURATION_S: f64 = 604_800.0;

/// The least an autofocus's range is, µm, as `autofocus` takes it.
pub const LEAST_RANGE_UM: f64 = 0.1;

/// The most an autofocus's range is, µm, as `autofocus` takes it.
pub const MOST_RANGE_UM: f64 = 2_000.0;

/// The most points a sequence takes: a frame every half second for almost 14 hours.
pub const MOST_POINTS: u64 = 100_000;

/// What a run of `sequence` takes: a frame at each interval for the duration, autofocused
/// first if asked, into a dataset called `name`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SequenceSettings {
    /// The time from one point to the next, s.
    #[schemars(range(min = 0.5, max = 86400.0))]
    pub interval_s: f64,
    /// How long it runs, from its start, s: its points are the start and each interval
    /// within it.
    #[schemars(range(min = 0.0, max = 604800.0))]
    pub duration_s: f64,
    /// Whether it autofocuses before each point's frame.
    pub autofocus: bool,
    /// How far each autofocus searches, µm, centred on where the stage stands.
    #[schemars(range(min = 0.1, max = 2000.0))]
    pub autofocus_range_um: f64,
    /// What the dataset is called in the Gallery: if this is empty, it is named by when the
    /// sequence started, in UTC.
    #[schemars(length(max = 64))]
    pub name: String,
}

impl Default for SequenceSettings {
    /// A frame every 30 s for 10 minutes, without autofocus, named by its time: 21 points.
    /// The range is `autofocus`'s own default.
    fn default() -> Self {
        Self {
            interval_s: 30.0,
            duration_s: 600.0,
            autofocus: false,
            autofocus_range_um: 120.0,
            name: String::new(),
        }
    }
}

impl SequenceSettings {
    /// The interval, to the nanosecond.
    pub fn interval(&self) -> Duration {
        nanos(self.interval_s)
    }

    /// The duration, to the nanosecond.
    pub fn duration(&self) -> Duration {
        nanos(self.duration_s)
    }

    /// When their points are due: [`ErrorKind::InvalidArgument`] if the interval is
    /// nothing.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
    pub fn schedule(&self) -> Result<Schedule> {
        Schedule::new(self.interval(), self.duration())
    }

    /// Every problem the schema can't see, each as `<setting>: <why>`: an interval, a
    /// duration or a range out of range, a name that can't be a dataset's, and more points
    /// than [`MOST_POINTS`]. Whether the instrument can autofocus is the run's to find out.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let within = |v: f64, least: f64, most: f64| v.is_finite() && v >= least && v <= most;
        let interval = within(self.interval_s, LEAST_INTERVAL_S, MOST_INTERVAL_S);
        if !interval {
            out.push(format!(
                "interval_s: {LEAST_INTERVAL_S} to {MOST_INTERVAL_S} s, not {}",
                self.interval_s
            ));
        }
        let duration = within(self.duration_s, 0.0, MOST_DURATION_S);
        if !duration {
            out.push(format!(
                "duration_s: 0 to {MOST_DURATION_S} s, not {}",
                self.duration_s
            ));
        }
        if !within(self.autofocus_range_um, LEAST_RANGE_UM, MOST_RANGE_UM) {
            out.push(format!(
                "autofocus_range_um: {LEAST_RANGE_UM} to {MOST_RANGE_UM} µm, not {}",
                self.autofocus_range_um
            ));
        }
        if !self.name.is_empty()
            && let Err(e) = check_dataset_name(&self.name)
        {
            out.push(format!("name: {}", e.message()));
        }
        if interval
            && duration
            && let Ok(schedule) = self.schedule()
            && schedule.points() > MOST_POINTS
        {
            out.push(format!(
                "interval_s and duration_s: {} points, more than the {MOST_POINTS} a sequence \
                 takes: make the interval longer or the duration shorter",
                schedule.points()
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

/// `seconds`, to the nearest nanosecond, so that tenths and hundredths count exactly: none
/// for less than nothing or what isn't a number.
fn nanos(seconds: f64) -> Duration {
    // A float casts to an integer saturating, and NaN to 0.
    Duration::from_nanos((seconds * 1e9).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::ErrorKind;
    use tetera_ext_api::ui::Settings;

    #[test]
    fn the_defaults_are_21_points_30_s_apart_without_autofocus_and_pass() {
        let defaults = SequenceSettings::default();
        defaults.check().unwrap();
        assert!(!defaults.autofocus);
        let schedule = defaults.schedule().unwrap();
        assert_eq!(schedule.points(), 21);
        assert_eq!(schedule.interval(), Duration::from_secs(30));
        assert_eq!(schedule.last(), Duration::from_secs(600));
    }

    #[test]
    fn seconds_count_to_the_nanosecond_so_whole_intervals_fit_their_duration() {
        let at = |interval_s: f64, duration_s: f64| SequenceSettings {
            interval_s,
            duration_s,
            ..SequenceSettings::default()
        };
        // 0.7 s three times is 2.1 s: four points, though neither is a float exactly.
        assert_eq!(at(0.7, 2.1).schedule().unwrap().points(), 4);
        assert_eq!(at(0.7, 2.1).interval(), Duration::from_millis(700));
        assert_eq!(at(10.0, 60.0).schedule().unwrap().points(), 7);
        assert_eq!(at(0.5, 0.0).schedule().unwrap().points(), 1);
        assert_eq!(at(f64::NAN, 1.0).interval(), Duration::ZERO);
        assert_eq!(at(-1.0, 1.0).interval(), Duration::ZERO);
        assert!(at(0.0, 1.0).schedule().is_err());
    }

    #[test]
    fn each_problem_is_named_and_all_are_said_at_once() {
        let bad = SequenceSettings {
            interval_s: 0.4,
            duration_s: -1.0,
            autofocus: true,
            autofocus_range_um: 0.0,
            name: " leading".to_owned(),
        };
        let problems = bad.problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert_eq!(problems[0], "interval_s: 0.5 to 86400 s, not 0.4");
        assert_eq!(problems[1], "duration_s: 0 to 604800 s, not -1");
        assert_eq!(problems[2], "autofocus_range_um: 0.1 to 2000 µm, not 0");
        assert!(problems[3].starts_with("name: "), "{problems:?}");
        let e = bad.check().unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(e.message(), problems.join("; "));

        let nan = SequenceSettings {
            interval_s: f64::NAN,
            duration_s: f64::INFINITY,
            ..SequenceSettings::default()
        };
        assert_eq!(nan.problems().len(), 2, "{:?}", nan.problems());
        // A range is checked whether autofocus is on or not, as the panel shows it so.
        let off = SequenceSettings {
            autofocus_range_um: 2_000.5,
            ..SequenceSettings::default()
        };
        assert_eq!(off.problems().len(), 1);
    }

    #[test]
    fn too_many_points_are_refused_naming_both_settings() {
        let most = SequenceSettings {
            interval_s: 1.0,
            duration_s: (MOST_POINTS - 1) as f64,
            ..SequenceSettings::default()
        };
        most.check().unwrap();
        assert_eq!(most.schedule().unwrap().points(), MOST_POINTS);
        let more = SequenceSettings {
            duration_s: MOST_POINTS as f64,
            ..most
        };
        assert_eq!(
            more.problems(),
            [
                "interval_s and duration_s: 100001 points, more than the 100000 a sequence \
              takes: make the interval longer or the duration shorter"
            ]
        );
        // The longest of both at once, a day apart for a week, is eight points.
        let longest = SequenceSettings {
            interval_s: MOST_INTERVAL_S,
            duration_s: MOST_DURATION_S,
            ..SequenceSettings::default()
        };
        longest.check().unwrap();
        assert_eq!(longest.schedule().unwrap().points(), 8);
    }

    #[test]
    fn the_schema_holds_the_limits_the_check_holds() {
        let settings = Settings::typed::<SequenceSettings>(VERSION).unwrap();
        let schema = &settings.schema().schema;
        let limits = |name: &str| {
            let property = &schema["properties"][name];
            (property["minimum"].as_f64(), property["maximum"].as_f64())
        };
        assert_eq!(
            limits("interval_s"),
            (Some(LEAST_INTERVAL_S), Some(MOST_INTERVAL_S))
        );
        assert_eq!(limits("duration_s"), (Some(0.0), Some(MOST_DURATION_S)));
        assert_eq!(
            limits("autofocus_range_um"),
            (Some(LEAST_RANGE_UM), Some(MOST_RANGE_UM))
        );
        assert_eq!(
            schema["properties"]["name"]["maxLength"].as_u64(),
            Some(tetera_ext_api::data::name::MAX_NAME as u64)
        );
        settings.check_migrations().unwrap();
        settings.check_schema().unwrap();
    }
}
