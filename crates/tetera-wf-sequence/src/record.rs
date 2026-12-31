//! What a sequence keeps of how it ran: its record, `sequence.json`, attached to its dataset
//! as it ends (ADR-0050), and what its run gives back.

use crate::settings::SequenceSettings;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tetera_ext_api::core::{Id, UtcTime};
use tetera_ext_api::data::Dataset;
use tetera_ext_api::data::card::Download;

/// The record's name among the dataset's artifacts.
pub const RECORD: &str = "sequence.json";

/// How a sequence ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// By itself, after its last point: its dataset is complete.
    Complete,
    /// Cancelled: its dataset keeps what it took, incomplete.
    Cancelled,
    /// Something failed: its dataset keeps what it took, incomplete.
    Failed,
}

/// A point whose frame was taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PointTaken {
    /// Its number, from 0.
    pub point: u64,
    /// When it was due, from the start, ms.
    #[serde(with = "tetera_ext_api::core::units::ms")]
    #[schemars(with = "f64")]
    pub due_ms: Duration,
    /// When its frame's exposure began, from the start, ms: its place's time.
    #[serde(with = "tetera_ext_api::core::units::ms")]
    #[schemars(with = "f64")]
    pub exposed_ms: Duration,
    /// Its frame's number in the dataset, once written: none for a frame taken that the
    /// sequence ended before writing.
    pub frame: Option<u64>,
    /// Where autofocus put the stage before the frame, z in µm, if it focused.
    pub focus_um: Option<f64>,
    /// Why autofocus failed before the frame, if it did: the frame was taken all the same.
    pub autofocus_error: Option<String>,
}

/// A sequence's record: its settings, each point it took and skipped, and how it ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SequenceRecord {
    /// The settings it ran with.
    pub settings: SequenceSettings,
    /// Its points: one at the start, then one each interval within the duration.
    pub points: u64,
    /// When it started, in UTC.
    pub started: UtcTime,
    /// How long it ran, from its start until it ended, ms.
    #[serde(with = "tetera_ext_api::core::units::ms")]
    #[schemars(with = "f64")]
    pub ran_ms: Duration,
    /// Each point taken, in order: its frame is the next in the dataset.
    pub taken: Vec<PointTaken>,
    /// The points skipped, whose intervals passed while the work before them ran.
    pub skipped: Vec<u64>,
    /// How it ended.
    pub ended: Ended,
    /// Why, if it was cancelled or failed.
    pub reason: Option<String>,
}

impl SequenceRecord {
    /// The points at which autofocus failed, and the frame was taken all the same.
    pub fn autofocus_failed(&self) -> Vec<u64> {
        (self.taken.iter())
            .filter(|t| t.autofocus_error.is_some())
            .map(|t| t.point)
            .collect()
    }
}

/// What a run of `sequence` gives back, as its job's output: the dataset it wrote, what of
/// it can be downloaded, as its card has them, and how it went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SequenceOutput {
    /// The dataset.
    pub dataset: Id<Dataset>,
    /// The frames it holds, one for each point taken.
    pub frames: u64,
    /// Its points.
    pub points: u64,
    /// The points skipped, whose intervals passed while the work before them ran.
    pub skipped: Vec<u64>,
    /// The points at which autofocus failed, and the frame was taken all the same.
    pub autofocus_failed: Vec<u64>,
    /// How long it ran, ms.
    #[serde(with = "tetera_ext_api::core::units::ms")]
    #[schemars(with = "f64")]
    pub ran_ms: Duration,
    /// What can be downloaded of it, its primary first: the Gallery serves each.
    pub downloads: Vec<Download>,
}

/// `d` for people, as a card says a duration: `12.5 s`, `4 min 05 s`, `2 h 03 min`.
pub fn spoken(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..60 => {
            let tenths = (d.as_secs_f64() * 10.0).round() / 10.0;
            match tenths.fract() == 0.0 {
                true => format!("{tenths:.0} s"),
                false => format!("{tenths:.1} s"),
            }
        }
        60..3_600 => format!("{} min {:02} s", secs / 60, secs % 60),
        _ => format!("{} h {:02} min", secs / 3_600, secs / 60 % 60),
    }
}

/// `points` for people: `point 3`, `points 3 and 4`, `points 3 to 5`.
pub fn named(points: &[u64]) -> String {
    match points {
        [] => "no point".to_owned(),
        [one] => format!("point {one}"),
        [first, second] => format!("points {first} and {second}"),
        [first, .., last] if last.checked_sub(*first) == u64::try_from(points.len() - 1).ok() => {
            format!("points {first} to {last}")
        }
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(u64::to_string).collect();
            format!("points {} and {last}", rest.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_said_as_a_card_says_them() {
        assert_eq!(spoken(Duration::ZERO), "0 s");
        assert_eq!(spoken(Duration::from_millis(12_340)), "12.3 s");
        assert_eq!(spoken(Duration::from_millis(59_960)), "60 s");
        assert_eq!(spoken(Duration::from_secs(60)), "1 min 00 s");
        assert_eq!(spoken(Duration::from_secs(245)), "4 min 05 s");
        assert_eq!(spoken(Duration::from_secs(7_380)), "2 h 03 min");
    }

    #[test]
    fn points_are_named_in_a_run_or_listed() {
        assert_eq!(named(&[]), "no point");
        assert_eq!(named(&[3]), "point 3");
        assert_eq!(named(&[3, 4]), "points 3 and 4");
        assert_eq!(named(&[3, 4, 5]), "points 3 to 5");
        assert_eq!(named(&[1, 3, 4]), "points 1, 3 and 4");
        assert_eq!(named(&[3, 7]), "points 3 and 7");
    }

    #[test]
    fn a_record_names_its_failed_autofocus_and_reads_back() {
        let taken = |point: u64, autofocus_error: Option<&str>| PointTaken {
            point,
            due_ms: Duration::from_secs(point * 30),
            exposed_ms: Duration::from_secs(point * 30) + Duration::from_millis(1_500),
            frame: Some(point),
            focus_um: autofocus_error.is_none().then_some(12.5),
            autofocus_error: autofocus_error.map(str::to_owned),
        };
        let record = SequenceRecord {
            settings: SequenceSettings::default(),
            points: 21,
            started: UtcTime::UNIX_EPOCH,
            ran_ms: Duration::from_millis(61_500),
            taken: vec![taken(0, None), taken(1, Some("no focus")), taken(2, None)],
            skipped: vec![3],
            ended: Ended::Cancelled,
            reason: Some("cancelled by app".to_owned()),
        };
        assert_eq!(record.autofocus_failed(), [1]);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["ended"], "cancelled");
        assert_eq!(json["ran_ms"], 61_500.0);
        assert_eq!(json["taken"][1]["exposed_ms"], 31_500.0);
        let back: SequenceRecord = serde_json::from_value(json).unwrap();
        assert_eq!(back, record);
    }
}
