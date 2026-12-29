//! Where the stage was while frames streamed, and when each frame saw what it shows: how a
//! sweep's frames are put against z (ADR-0042).
//!
//! **A frame's time** ([`seen_at`]) is the middle of its exposure, from its metadata alone: its
//! first row's start, half its exposure, and, for a rolling shutter, half its rows' line
//! times, so the middle of its middle row. Its sharpness is its rows' together, so that is
//! where the stage stood for it on the whole, the frame's rows at heights either side of it.
//!
//! **The stage's z** ([`Track`]) comes from its readings on the same clock: between two, by a
//! straight line, as a stage sweeping at a steady speed moves. A sweep reads the stage as each
//! frame comes, so its frames lie between readings no more than a frame or two apart.

use std::time::Duration;
use tetera_ext_api::core::{FrameMeta, MonoTime};

/// When `meta`'s frame saw what it shows, `rows` rows tall: the middle of its middle row's
/// exposure.
pub fn seen_at(meta: &FrameMeta, rows: u32) -> MonoTime {
    let line = meta.line_time.unwrap_or_default();
    let rows_between = line.saturating_mul(rows.saturating_sub(1)) / 2;
    meta.midpoint().saturating_add(rows_between)
}

/// The stage's z over a while, from its readings: at any time between the first and the
/// last, by a straight line between the readings either side.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    readings: Vec<(MonoTime, f64)>,
}

impl Track {
    /// No readings yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a reading of `z`, µm, taken at `at`. One taken before the last is out of order,
    /// and left out; one at the same time as the last replaces it.
    pub fn push(&mut self, at: MonoTime, z: f64) {
        match self.readings.last_mut() {
            Some(last) if at < last.0 => {}
            Some(last) if at == last.0 => last.1 = z,
            _ => self.readings.push((at, z)),
        }
    }

    /// Its readings, in time order.
    pub fn readings(&self) -> &[(MonoTime, f64)] {
        &self.readings
    }

    /// The z at `t`: None before the first reading or after the last.
    pub fn z_at(&self, t: MonoTime) -> Option<f64> {
        let after = self.readings.partition_point(|&(at, _)| at < t);
        let &(t1, z1) = self.readings.get(after)?;
        if t1 == t {
            return Some(z1);
        }
        let &(t0, z0) = self.readings.get(after.checked_sub(1)?)?;
        let span = secs(t1.saturating_since(t0));
        let part = secs(t.saturating_since(t0));
        Some(z0 + (z1 - z0) * part / span)
    }
}

/// `d` in seconds.
fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::{Timestamp, UtcTime};

    fn ms(n: u64) -> MonoTime {
        MonoTime::from_duration(Duration::from_millis(n))
    }

    /// A frame's metadata, its first row exposed from `start_ms` for `exposure_ms`, its rows
    /// `line_us` apart.
    fn meta(start_ms: u64, exposure_ms: u64, line_us: Option<u64>) -> FrameMeta {
        FrameMeta {
            exposure_start: Timestamp {
                mono: ms(start_ms),
                utc: UtcTime::default(),
            },
            exposure_end: ms(start_ms + exposure_ms),
            exposure: Duration::from_millis(exposure_ms),
            line_time: line_us.map(Duration::from_micros),
            ..FrameMeta::default()
        }
    }

    #[test]
    fn a_frame_is_seen_at_the_middle_of_its_middle_rows_exposure() {
        // A global shutter: the middle of its exposure.
        assert_eq!(seen_at(&meta(100, 10, None), 1_200), ms(105));
        // A rolling one, of 1,200 rows 50 µs apart: 1,199 line times from the first row's
        // middle to the last's, so half of them to the middle.
        let rolling = seen_at(&meta(100, 10, Some(50)), 1_200);
        assert_eq!(
            rolling,
            ms(105).saturating_add(Duration::from_micros(29_975))
        );
        // One row: its own middle.
        assert_eq!(seen_at(&meta(100, 10, Some(50)), 1), ms(105));
    }

    #[test]
    fn the_track_is_a_straight_line_between_its_readings() {
        let mut track = Track::new();
        assert_eq!(track.z_at(ms(0)), None, "no readings");
        track.push(ms(0), 10.0);
        assert_eq!(track.z_at(ms(0)), Some(10.0), "on the one reading");
        track.push(ms(100), 20.0);
        track.push(ms(300), 20.0);
        assert_eq!(track.z_at(ms(25)), Some(12.5));
        assert_eq!(track.z_at(ms(90)), Some(19.0));
        assert_eq!(track.z_at(ms(100)), Some(20.0));
        assert_eq!(track.z_at(ms(200)), Some(20.0), "still between them");
        // Outside its readings, nothing.
        assert_eq!(track.z_at(ms(301)), None);
        // Out of order, left out; at the same time, replaced.
        track.push(ms(50), 99.0);
        track.push(ms(300), 30.0);
        assert_eq!(
            track.readings(),
            [(ms(0), 10.0), (ms(100), 20.0), (ms(300), 30.0)]
        );
        assert_eq!(track.z_at(ms(200)), Some(25.0));
        // Before the first.
        let mut late = Track::new();
        late.push(ms(10), 1.0);
        late.push(ms(20), 2.0);
        assert_eq!(late.z_at(ms(5)), None);
    }
}
