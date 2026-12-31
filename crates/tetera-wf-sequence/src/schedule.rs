//! A sequence's points, and what is due when (ADR-0050, after microscope's ADR-0031): one at
//! the start, then one each interval within the duration. A point runs within its own
//! interval or not at all, so a sequence that falls behind skips points rather than running
//! them late, one after another, to catch up.

use std::time::Duration;
use tetera_ext_api::core::{Error, Result};

/// When a sequence's points are due: every `interval` from the start, within `duration`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    interval: Duration,
    duration: Duration,
}

/// What a sequence does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Wait this long for the next point.
    Wait(Duration),
    /// Run point `index` now, skipping the `skipped` before it, whose intervals have passed.
    Run {
        /// The point's number, from 0.
        index: u64,
        /// How many points before it are skipped.
        skipped: u64,
    },
    /// Every point has run or been skipped: the last `skipped` were skipped.
    Done {
        /// How many points at the end are skipped.
        skipped: u64,
    },
}

impl Schedule {
    /// Points every `interval` for `duration`: [`ErrorKind::InvalidArgument`] if `interval`
    /// is nothing.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_ext_api::core::ErrorKind::InvalidArgument
    pub fn new(interval: Duration, duration: Duration) -> Result<Self> {
        if interval.is_zero() {
            return Err(Error::invalid_argument("the interval must be more than 0"));
        }
        Ok(Self { interval, duration })
    }

    /// The time between points.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// How long it runs: its points are within it.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// How many points: one at the start, then one each interval within the duration.
    pub fn points(&self) -> u64 {
        let count = self.duration.as_nanos() / self.interval.as_nanos();
        u64::try_from(count).unwrap_or(u64::MAX).saturating_add(1)
    }

    /// When point `index` is due, from the start.
    pub fn at(&self, index: u64) -> Duration {
        let nanos = self.interval.as_nanos() * u128::from(index);
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }

    /// When the last point is due, from the start.
    pub fn last(&self) -> Duration {
        self.at(self.points() - 1)
    }

    /// What to do `elapsed` after the start, `next` being the first point not yet run or
    /// skipped.
    pub fn due(&self, elapsed: Duration, next: u64) -> Due {
        let points = self.points();
        if next >= points {
            return Due::Done { skipped: 0 };
        }
        let at = self.at(next);
        if elapsed < at {
            return Due::Wait(at - elapsed);
        }
        // The point whose interval `elapsed` is in.
        let current = elapsed.as_nanos() / self.interval.as_nanos();
        let current = u64::try_from(current).unwrap_or(u64::MAX);
        if current >= points {
            return Due::Done {
                skipped: points - next,
            };
        }
        Due::Run {
            index: current,
            skipped: current - next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn schedule(interval: f64, duration: f64) -> Schedule {
        Schedule::new(seconds(interval), seconds(duration)).unwrap()
    }

    /// Runs `schedule` on a clock of its own, each point's work taking `takes(k)` seconds:
    /// each point run, and when, and the points skipped.
    fn run(schedule: &Schedule, takes: impl Fn(u64) -> f64) -> (Vec<(u64, f64)>, u64) {
        let (mut now, mut next, mut skipped) = (Duration::ZERO, 0, 0);
        let mut ran = Vec::new();
        loop {
            match schedule.due(now, next) {
                Due::Wait(wait) => now += wait,
                Due::Run {
                    index,
                    skipped: late,
                } => {
                    ran.push((index, now.as_secs_f64()));
                    skipped += late;
                    now += seconds(takes(index));
                    next = index + 1;
                }
                Due::Done { skipped: late } => return (ran, skipped + late),
            }
        }
    }

    #[test]
    fn points_are_at_the_start_then_each_interval_within_the_duration() {
        assert_eq!(schedule(10.0, 60.0).points(), 7);
        assert_eq!(schedule(10.0, 65.0).points(), 7);
        assert_eq!(schedule(10.0, 5.0).points(), 1);
        assert_eq!(schedule(10.0, 0.0).points(), 1);
        // Tenths of a second, counted exactly.
        assert_eq!(schedule(0.1, 1.0).points(), 11);
        assert_eq!(schedule(10.0, 60.0).at(3), seconds(30.0));
        assert_eq!(schedule(10.0, 65.0).last(), seconds(60.0));
        assert_eq!(schedule(10.0, 5.0).last(), Duration::ZERO);
    }

    #[test]
    fn on_time_every_point_runs_at_its_time() {
        let (ran, skipped) = run(&schedule(10.0, 30.0), |_| 2.0);
        assert_eq!(ran, [(0, 0.0), (1, 10.0), (2, 20.0), (3, 30.0)]);
        assert_eq!(skipped, 0);
        assert_eq!(
            schedule(10.0, 30.0).due(seconds(13.0), 2),
            Due::Wait(seconds(7.0))
        );
    }

    #[test]
    fn a_late_point_runs_within_its_interval_and_later_ones_are_skipped() {
        // Point 2 takes 25 s: point 3's interval passes, and point 4 starts late, at 45 s,
        // within its own.
        let (ran, skipped) = run(&schedule(10.0, 60.0), |k| if k == 2 { 25.0 } else { 1.0 });
        assert_eq!(
            ran,
            [
                (0, 0.0),
                (1, 10.0),
                (2, 20.0),
                (4, 45.0),
                (5, 50.0),
                (6, 60.0)
            ]
        );
        assert_eq!(skipped, 1);
        // Points never run back to back to catch up.
        let (ran, skipped) = run(&schedule(10.0, 60.0), |_| 15.0);
        let indices: Vec<u64> = ran.iter().map(|(k, _)| *k).collect();
        assert_eq!(indices, [0, 1, 3, 4, 6]);
        assert_eq!(skipped, 2);
    }

    #[test]
    fn a_point_a_little_late_runs_at_once_and_one_on_its_time_waits_for_none() {
        let s = schedule(10.0, 60.0);
        assert_eq!(
            s.due(seconds(19.5), 1),
            Due::Run {
                index: 1,
                skipped: 0
            }
        );
        assert_eq!(
            s.due(seconds(20.0), 2),
            Due::Run {
                index: 2,
                skipped: 0
            }
        );
        // The last point's interval runs past the duration, as each other's does.
        assert_eq!(
            s.due(seconds(69.9), 6),
            Due::Run {
                index: 6,
                skipped: 0
            }
        );
        assert_eq!(s.due(seconds(70.0), 6), Due::Done { skipped: 1 });
        assert_eq!(s.due(seconds(70.0), 7), Due::Done { skipped: 0 });
    }

    #[test]
    fn points_whose_intervals_pass_at_the_end_are_skipped() {
        // The first point takes past the end and the last point's interval.
        let (ran, skipped) = run(&schedule(10.0, 20.0), |_| 35.0);
        assert_eq!(ran, [(0, 0.0)]);
        assert_eq!(skipped, 2);
    }

    #[test]
    fn a_schedule_needs_an_interval() {
        let refused = Schedule::new(Duration::ZERO, seconds(10.0)).unwrap_err();
        assert_eq!(
            refused.kind(),
            tetera_ext_api::core::ErrorKind::InvalidArgument
        );
        assert_eq!(refused.message(), "the interval must be more than 0");
        // The longest a sequence may run, at its shortest interval, counts in whole
        // nanoseconds without overflowing.
        let week = schedule(0.5, 604_800.0);
        assert_eq!(week.points(), 1_209_601);
        assert_eq!(week.last(), seconds(604_800.0));
    }
}
