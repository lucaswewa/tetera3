//! What a frame carries besides its pixels (ADR-0006): where it is in its stream, which
//! device made it, and when and how it was exposed. What the instrument was doing around
//! it, such as the stage's position, is the dataset's record (P0.10), not the frame's.

use super::format::Binning;
use crate::geometry::Rect;
use crate::id::Id;
use crate::time::{MonoTime, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// What a device's [`Id`] names: a camera, a stage or a light, as the HAL opens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {}

/// A frame's metadata.
///
/// `exposure_start` and `exposure_end` are the first row's. With a rolling shutter, each
/// row starts `line_time` after the one above it: [`FrameMeta::row_midpoint`] places a row.
///
/// **A setting changed while the device streams.** `exposure` and `gain` are what the
/// device was set to. A frame whose exposure began after the call that changed them had
/// returned was taken with the new settings, and says so. A frame whose exposure began
/// before may have been taken with the old settings or the new, and may say either: the
/// frame in flight keeps the exposure it began with, and a gain applied as it is read out
/// may reach it. So a frame's settings are exact from the first frame whose exposure began
/// after the last change. Which frame that is goes by when each exposure truly began, which
/// `exposure_start` places as nearly as the device's stamps do. `exposure_end`, where the
/// device works it out from `exposure`, is as near as `exposure` is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameMeta {
    /// The frame's place in its device's stream, from 0.
    pub seq: u64,
    /// The device that made it; none for a frame that processing made.
    pub device: Option<Id<Device>>,
    /// When the first row's exposure started, on both clocks.
    pub exposure_start: Timestamp,
    /// When the first row's exposure ended, on the monotonic clock.
    pub exposure_end: MonoTime,
    /// The exposure the camera was set to, in ms; exact as [`FrameMeta`] says, for a frame
    /// whose exposure began after the last change.
    #[serde(with = "crate::units::ms")]
    #[schemars(with = "f64")]
    pub exposure: Duration,
    /// With a rolling shutter, the time from one row's start to the next's, in ms; `null`
    /// for a global shutter.
    #[serde(with = "crate::units::ms_opt", default)]
    #[schemars(with = "Option<f64>")]
    pub line_time: Option<Duration>,
    /// The camera's gain, as a factor: 1 is none. Exact as [`FrameMeta`] says, as the
    /// exposure is.
    pub gain: f64,
    /// The region of the sensor read out, in the sensor's pixels.
    pub roi: Rect,
    /// The binning.
    pub binning: Binning,
    /// Frames lost just before this one, by the device or because the pool ran out.
    pub dropped_before: u64,
}

impl Default for FrameMeta {
    fn default() -> Self {
        Self {
            seq: 0,
            device: None,
            exposure_start: Timestamp::default(),
            exposure_end: MonoTime::ZERO,
            exposure: Duration::ZERO,
            line_time: None,
            gain: 1.0,
            roi: Rect::default(),
            binning: Binning::NONE,
            dropped_before: 0,
        }
    }
}

impl FrameMeta {
    /// The middle of the first row's exposure.
    pub fn midpoint(&self) -> MonoTime {
        let start = self.exposure_start.mono;
        let half = self.exposure_end.saturating_since(start) / 2;
        start.checked_add(half).unwrap_or(self.exposure_end)
    }

    /// The middle of row `row`'s exposure: the first row's, plus `row` line times.
    pub fn row_midpoint(&self, row: u32) -> MonoTime {
        let delay = self.line_time.unwrap_or_default().saturating_mul(row);
        self.midpoint().saturating_add(delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::UtcTime;

    fn exposed(start_ms: u64, end_ms: u64) -> FrameMeta {
        let at = |ms| MonoTime::from_duration(Duration::from_millis(ms));
        FrameMeta {
            exposure_start: Timestamp {
                mono: at(start_ms),
                utc: UtcTime::from_unix_nanos(1_766_000_000_000_000_000),
            },
            exposure_end: at(end_ms),
            ..FrameMeta::default()
        }
    }

    #[test]
    fn the_midpoint_is_halfway_through_the_first_row() {
        let ms = |t: MonoTime| t.as_duration().as_millis();
        assert_eq!(ms(exposed(100, 120).midpoint()), 110);
        assert_eq!(ms(exposed(5, 5).midpoint()), 5);
        assert_eq!(
            ms(exposed(9, 3).midpoint()),
            9,
            "a backwards exposure has no length"
        );
    }

    #[test]
    fn a_rolling_shutter_delays_each_row() {
        let mut meta = exposed(100, 120);
        meta.line_time = Some(Duration::from_micros(10));
        let at = |d: Duration| MonoTime::from_duration(d);
        assert_eq!(meta.row_midpoint(0), at(Duration::from_millis(110)));
        let last = Duration::from_millis(110) + Duration::from_micros(36_470);
        assert_eq!(meta.row_midpoint(3_647), at(last));
        meta.line_time = None;
        assert_eq!(
            meta.row_midpoint(3_647),
            meta.midpoint(),
            "a global shutter"
        );
        meta.line_time = Some(Duration::MAX);
        assert_eq!(meta.row_midpoint(2), MonoTime::MAX, "it saturates");
    }

    #[test]
    fn metadata_round_trips_with_durations_in_milliseconds() {
        let meta = FrameMeta {
            seq: 41,
            device: Some(Id::new()),
            exposure: Duration::from_micros(12_500),
            line_time: Some(Duration::from_nanos(10_500)),
            gain: 2.0,
            roi: Rect::new(0, 0, 2_736, 1_824),
            binning: Binning::new(2, 2).unwrap(),
            dropped_before: 1,
            ..exposed(100, 112)
        };
        let json = serde_json::to_value(&meta).unwrap();
        assert_eq!(
            (json["exposure"].as_f64(), json["line_time"].as_f64()),
            (Some(12.5), Some(0.0105))
        );
        assert_eq!(json["exposure_start"]["mono"], 100_000_000);
        assert_eq!(serde_json::from_value::<FrameMeta>(json).unwrap(), meta);
        let global = serde_json::to_value(FrameMeta::default()).unwrap();
        assert!(global["line_time"].is_null() && global["device"].is_null());
        let back = serde_json::from_value::<FrameMeta>(global).unwrap();
        assert_eq!(back, FrameMeta::default());
    }
}
