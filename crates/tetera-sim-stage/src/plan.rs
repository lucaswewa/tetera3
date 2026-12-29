//! What the stage does from a command on: a plan of legs, one after another, each part of a
//! motion profile in one of grblHAL's states, worked out from the time alone; and where its
//! carriage is, which follows its motors through each axis's play.
//!
//! The motors go where the plan puts them; the carriage, and the slide on it, follows each
//! axis's motor within half its play either way, as a dead band: a motor that keeps on one
//! way pushes the carriage along, and one that turns back turns through the play before the
//! carriage moves. Each leg is a straight line, so along it each motor keeps to one way, and
//! the carriage at any moment of a leg follows from where it was as the leg began.

use crate::grbl::{Alarm, GrblState};
use crate::motion::Profile;
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{MonoTime, StagePos, Um};

/// Where the carriage is once the motors are at `motor`, from `carriage`, through each axis's
/// `play`: within half the play of the motor, moved no more than it must be.
pub(crate) fn follow(play: [f64; 3], carriage: StagePos, motor: StagePos) -> StagePos {
    let along = |play: f64, c: Um, m: Um| {
        let half = play / 2.0;
        Um(c.um().clamp(m.um() - half, m.um() + half))
    };
    StagePos::new(
        along(play[0], carriage.x, motor.x),
        along(play[1], carriage.y, motor.y),
        along(play[2], carriage.z, motor.z),
    )
}

/// A stretch of a plan: part of a profile, in one state.
#[derive(Debug, Clone)]
struct Leg {
    start: MonoTime,
    profile: Arc<Profile>,
    /// How far into the profile the leg starts.
    into: Duration,
    takes: Duration,
    state: GrblState,
    /// Where the carriage is as the leg starts.
    carriage: StagePos,
}

impl Leg {
    fn end(&self) -> MonoTime {
        self.start.saturating_add(self.takes)
    }

    /// Where its motors are at `t`: where it starts, before it does.
    fn position(&self, t: MonoTime) -> StagePos {
        let into = (self.into).saturating_add(t.saturating_since(self.start).min(self.takes));
        self.profile.position(into)
    }
}

/// What the stage does from a command on: its legs, one after another, and its state once
/// they end.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    /// Where its motors rest before its legs, and for good if it has none.
    rest: StagePos,
    /// Where its carriage is then.
    carriage: StagePos,
    legs: Vec<Leg>,
    /// Its state once its legs end.
    after: GrblState,
    /// Why it is in alarm, once its legs end, if it is.
    alarm: Option<Alarm>,
    /// Whether it homes: once it ends, the carriage is where the motors say, as the switches
    /// found it.
    homes: bool,
    /// Whether it is a hold: a hold of it changes nothing more.
    held: bool,
    /// Each axis's play, µm.
    play: [f64; 3],
}

impl Plan {
    /// Still, its motors at `rest` and its carriage at `carriage`, in `state`, for `alarm`
    /// if it is in alarm.
    pub(crate) fn still(
        rest: StagePos,
        carriage: StagePos,
        state: GrblState,
        alarm: Option<Alarm>,
        play: [f64; 3],
    ) -> Self {
        Self {
            rest,
            carriage,
            legs: Vec::new(),
            after: state,
            alarm,
            homes: false,
            held: false,
            play,
        }
    }

    /// Legs one after another from `start`, each a profile, how long it takes and its state,
    /// from where the carriage is, `carriage`; idle once they end. The first profile starts
    /// where the motors are.
    pub(crate) fn legs(
        start: MonoTime,
        carriage: StagePos,
        profiles: Vec<(Profile, Duration, GrblState)>,
        play: [f64; 3],
    ) -> Self {
        let rest = profiles
            .first()
            .map_or(StagePos::default(), |(p, _, _)| p.from());
        let mut at = start;
        let mut follows = carriage;
        let mut legs: Vec<Leg> = Vec::new();
        for (profile, takes, state) in profiles {
            let leg = Leg {
                start: at,
                profile: Arc::new(profile),
                into: Duration::ZERO,
                takes,
                state,
                carriage: follows,
            };
            follows = follow(play, follows, leg.position(leg.end()));
            at = leg.end();
            legs.push(leg);
        }
        Self {
            rest,
            carriage,
            legs,
            after: GrblState::Idle,
            alarm: None,
            homes: false,
            held: false,
            play,
        }
    }

    /// The same plan as a homing: once it ends, the carriage is where the motors are.
    pub(crate) fn homing(self) -> Self {
        Self {
            homes: true,
            ..self
        }
    }

    /// The same plan stalling: its first leg stops dead halfway through its time, and the
    /// stage is in alarm from there, a motor fault.
    pub(crate) fn stalling(mut self) -> Self {
        self.legs.truncate(1);
        if let Some(first) = self.legs.first_mut() {
            first.takes /= 2;
        }
        Self {
            after: GrblState::Alarm,
            alarm: Some(Alarm::MotorFault),
            ..self
        }
    }

    /// The leg under way at `t`, if any.
    fn leg(&self, t: MonoTime) -> Option<&Leg> {
        self.legs.iter().find(|leg| t < leg.end())
    }

    /// When its last leg ends: its start, or the dawn of time, for a plan with none.
    pub(crate) fn end(&self) -> MonoTime {
        self.legs.last().map_or(MonoTime::ZERO, Leg::end)
    }

    /// Where its motors are at `t`.
    pub(crate) fn position(&self, t: MonoTime) -> StagePos {
        match self.leg(t) {
            Some(leg) => leg.position(t),
            None => (self.legs.last()).map_or(self.rest, |leg| leg.position(leg.end())),
        }
    }

    /// Where its carriage is at `t`: where the slide on the stage truly is.
    pub(crate) fn carriage(&self, t: MonoTime) -> StagePos {
        match self.leg(t) {
            Some(leg) => follow(self.play, leg.carriage, leg.position(t)),
            None => match self.legs.last() {
                None => self.carriage,
                Some(last) if self.homes => last.position(last.end()),
                Some(last) => follow(self.play, last.carriage, last.position(last.end())),
            },
        }
    }

    /// Its state at `t`.
    pub(crate) fn state(&self, t: MonoTime) -> GrblState {
        self.leg(t).map_or(self.after, |leg| leg.state)
    }

    /// Why it is in alarm at `t`, if it is.
    pub(crate) fn alarm(&self, t: MonoTime) -> Option<Alarm> {
        (self.state(t) == GrblState::Alarm)
            .then_some(self.alarm)
            .flatten()
    }

    /// Whether it is a hold already.
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// Whether it homes: once it ends, its carriage is where its motors are.
    pub(crate) fn homes(&self) -> bool {
        self.homes
    }

    /// The plan held at `t`: a move or a jog slows to rest from there, as a feed hold or a
    /// jog's cancel does, a move in the hold state; any leg after it is dropped. Homing isn't
    /// held. Idle once it is at rest.
    pub(crate) fn hold(&self, t: MonoTime) -> Plan {
        let Some(leg) = self.leg(t) else {
            return self.clone();
        };
        let into = (leg.into).saturating_add(t.saturating_since(leg.start));
        let held = leg.profile.hold(into);
        let takes = held.duration().saturating_sub(into);
        let state = match leg.state {
            GrblState::Run => GrblState::Hold,
            other => other,
        };
        let carriage = self.carriage(t);
        Plan {
            rest: self.position(t),
            carriage,
            legs: vec![Leg {
                start: t,
                profile: Arc::new(held),
                into,
                takes,
                state,
                carriage,
            }],
            after: GrblState::Idle,
            alarm: None,
            homes: false,
            held: true,
            play: self.play,
        }
    }

    /// The plan stopped dead at `t`, as a reset, a limit switch or a lost connection stops
    /// it: still where it was then, in `state`, for `alarm` if it is in alarm.
    pub(crate) fn stopped(&self, t: MonoTime, state: GrblState, alarm: Option<Alarm>) -> Plan {
        Plan::still(self.position(t), self.carriage(t), state, alarm, self.play)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::AxisLimits;

    const LIMITS: [AxisLimits; 3] = [AxisLimits {
        max_speed: 1_000.0,
        acceleration: 10_000.0,
    }; 3];

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn t(ms_: u64) -> MonoTime {
        MonoTime::from_duration(ms(ms_))
    }

    /// A move from `from` to each of `points`, in turn, each a leg in `Run`.
    fn moves(from: StagePos, carriage: StagePos, points: &[StagePos], play: [f64; 3]) -> Plan {
        let mut here = from;
        let mut profiles = Vec::new();
        for &to in points {
            let p = Profile::new(here, to, None, &LIMITS).unwrap();
            let takes = p.duration();
            profiles.push((p, takes, GrblState::Run));
            here = to;
        }
        Plan::legs(MonoTime::ZERO, carriage, profiles, play)
    }

    #[test]
    fn the_carriage_follows_within_half_the_play_and_lags_only_when_turned_back() {
        let play = [10.0, 0.0, 4.0];
        // Pushed along: half the play behind the motor, the way it moved.
        assert_eq!(
            follow(play, at(0.0, 0.0, 0.0), at(100.0, 50.0, -20.0)),
            at(95.0, 50.0, -18.0)
        );
        // Turned back by less than the play: the carriage stays put.
        assert_eq!(
            follow(play, at(95.0, 50.0, -18.0), at(92.0, 50.0, -17.0)),
            at(95.0, 50.0, -18.0)
        );
        // Turned back by more: now half the play ahead of it.
        assert_eq!(
            follow(play, at(95.0, 50.0, -18.0), at(80.0, 50.0, -10.0)),
            at(85.0, 50.0, -12.0)
        );
        // With no play, the carriage is the motor.
        assert_eq!(
            follow([0.0; 3], at(1.0, 2.0, 3.0), at(7.0, 8.0, 9.0)),
            at(7.0, 8.0, 9.0)
        );
    }

    #[test]
    fn a_plan_s_carriage_follows_its_motors_leg_by_leg() {
        let play = [10.0, 0.0, 0.0];
        // Out to 100 and back to 60, as a compensated move goes past and back.
        let plan = moves(
            StagePos::default(),
            StagePos::default(),
            &[at(100.0, 0.0, 0.0), at(60.0, 0.0, 0.0)],
            play,
        );
        let end = plan.end();
        assert_eq!(plan.position(end), at(60.0, 0.0, 0.0));
        assert_eq!(
            plan.carriage(end),
            at(65.0, 0.0, 0.0),
            "half the play ahead"
        );
        assert_eq!(plan.state(end), GrblState::Idle);
        // Partway out, it lags; at the turn, it lags still, until the motor has turned back
        // through the play.
        let first = plan.legs[0].end();
        assert_eq!(plan.carriage(first), at(95.0, 0.0, 0.0));
        let partway = plan.legs[1].start.saturating_add(ms(1));
        assert!(
            plan.position(partway).x.um() > 90.0,
            "within the play of the turn"
        );
        assert_eq!(plan.carriage(partway), at(95.0, 0.0, 0.0));
        // Before it starts, both are where it was.
        assert_eq!(
            (plan.position(MonoTime::ZERO), plan.carriage(MonoTime::ZERO)),
            (StagePos::default(), StagePos::default())
        );
    }

    #[test]
    fn a_hold_comes_to_rest_on_its_line_and_drops_the_legs_after_it() {
        let plan = moves(
            StagePos::default(),
            StagePos::default(),
            &[at(1_000.0, 0.0, 0.0), at(0.0, 0.0, 0.0)],
            [2.0, 0.0, 0.0],
        );
        let held = plan.hold(t(500));
        assert!(held.held() && !plan.held());
        assert_eq!(held.state(t(500)), GrblState::Hold);
        let end = held.end();
        let rest = held.position(end);
        assert!(rest.x.um() > plan.position(t(500)).x.um() && rest.x.um() < 1_000.0);
        assert_eq!(held.state(end), GrblState::Idle);
        assert_eq!(held.carriage(end), at(rest.x.um() - 1.0, 0.0, 0.0));
        // Where it was at the hold, to the float's last bits.
        let near = |a: StagePos, b: StagePos| a.distance(&b).um() < 1e-9;
        assert!(near(held.position(t(500)), plan.position(t(500))));
        assert!(near(held.carriage(t(500)), plan.carriage(t(500))));
        // Held once it is over, nothing changes.
        assert_eq!(plan.hold(plan.end()).position(t(10_000)), at(0.0, 0.0, 0.0));
    }

    #[test]
    fn a_stall_stops_dead_halfway_through_its_time_in_alarm() {
        let plan = moves(
            StagePos::default(),
            StagePos::default(),
            &[at(1_000.0, 0.0, 0.0), at(990.0, 0.0, 0.0)],
            [0.0; 3],
        );
        let whole = plan.legs[0].takes;
        let stalled = plan.stalling();
        assert_eq!(stalled.end(), MonoTime::from_duration(whole / 2));
        let end = stalled.end();
        assert_eq!(
            stalled.position(end),
            stalled.legs[0].profile.position(whole / 2)
        );
        assert_eq!(
            (stalled.state(end), stalled.alarm(end)),
            (GrblState::Alarm, Some(Alarm::MotorFault))
        );
        assert_eq!(stalled.alarm(MonoTime::ZERO), None, "not until it stalls");
    }

    #[test]
    fn homing_leaves_the_carriage_where_the_motors_are() {
        let play = [6.0, 6.0, 6.0];
        let profile =
            Profile::new(at(100.0, 0.0, 0.0), StagePos::default(), None, &LIMITS).unwrap();
        let takes = profile.duration();
        let plan = Plan::legs(
            MonoTime::ZERO,
            at(100.0, 0.0, 0.0),
            vec![(profile, takes, GrblState::Home)],
            play,
        );
        let end = plan.end();
        assert_eq!(plan.carriage(end), at(3.0, 0.0, 0.0), "a move lags");
        let homed = plan.homing();
        assert_eq!(homed.carriage(end), StagePos::default(), "homing doesn't");
        assert!(homed.carriage(MonoTime::from_duration(takes / 2)).x.um() > 3.0);
    }

    #[test]
    fn stopped_dead_it_stays_where_it_was_in_its_state() {
        let plan = moves(
            StagePos::default(),
            StagePos::default(),
            &[at(1_000.0, 0.0, 0.0)],
            [4.0, 0.0, 0.0],
        );
        let stopped = plan.stopped(t(300), GrblState::Alarm, Some(Alarm::HardLimit));
        let there = plan.position(t(300));
        assert_eq!(stopped.position(t(5_000)), there);
        assert_eq!(stopped.carriage(t(5_000)), at(there.x.um() - 2.0, 0.0, 0.0));
        assert_eq!(stopped.alarm(t(5_000)), Some(Alarm::HardLimit));
        assert_eq!(stopped.end(), MonoTime::ZERO);
    }
}
