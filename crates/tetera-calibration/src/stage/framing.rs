//! Where the record's positions count from: the stage's frame as it was when they were
//! measured, and the arithmetic that puts them in the frame as it counts now.
//!
//! The workflows drive the stage in the `stage` Thing's frame (P1.17): from the origin that
//! `set_zero_position` set, which isn't kept, each axis the way `axis_inverted` says, which
//! is. So the same place of the carriage reads differently once the app recentres, once the
//! server starts again, or once an axis is turned. What stays is the stage's own count, and
//! the frame's travel is that count's ends, moved with the origin and turned with an axis.
//! So a position `p`, counted in a frame whose axis travels `min` to `max`, lies `p − min`
//! from the travel's low end of the stage's own, or `max − p` where the frame counts the
//! axis the other way; and that distance gives the position in any other frame of the same
//! stage.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tetera_core::Result;
use tetera_hal::{Axis, Span, Stage};
use tetera_ui_api::{OwnerId, SettingsStore};

/// The owner whose settings keep which of the stage's axes its frame counts the other way,
/// as `axis_inverted`: the `stage` Thing's (P1.17).
pub const STAGE_OWNER: &str = "stage";

/// How the stage's frame counted along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisFraming {
    /// The axis's travel, in µm, as the stage's capabilities gave it in the frame.
    pub travel: Span,
    /// Whether the frame counted the axis the other way from the stage's own: the `stage`
    /// owner's `axis_inverted`.
    pub inverted: bool,
}

impl AxisFraming {
    /// The position `p`, counted in this framing, as `now` counts it. Along an axis whose
    /// travel isn't finite, the origin can't be followed: `p`, turned if `now` counts the
    /// axis the other way.
    pub fn to(&self, now: &AxisFraming, p: f64) -> f64 {
        let finite = |s: &Span| s.min.is_finite() && s.max.is_finite();
        if !finite(&self.travel) || !finite(&now.travel) {
            return self.by(now, p);
        }
        let from_low_end = if self.inverted {
            self.travel.max - p
        } else {
            p - self.travel.min
        };
        if now.inverted {
            now.travel.max - from_low_end
        } else {
            now.travel.min + from_low_end
        }
    }

    /// The displacement `d`, counted in this framing, as `now` counts it: turned if one
    /// counts the axis the other way from the other.
    pub fn by(&self, now: &AxisFraming, d: f64) -> f64 {
        if self.turns(now) { -d } else { d }
    }

    /// Whether `now` counts the axis the other way from this framing.
    pub fn turns(&self, now: &AxisFraming) -> bool {
        self.inverted != now.inverted
    }
}

/// How the stage's frame counted, along each axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Framing {
    /// Along x.
    pub x: AxisFraming,
    /// Along y.
    pub y: AxisFraming,
    /// Along z.
    pub z: AxisFraming,
}

impl Framing {
    /// How `stage` counts now: each axis's travel as its capabilities give it, and which
    /// axes count the other way, as `settings` keeps them for [`STAGE_OWNER`]. An axis the
    /// stage doesn't have travels nowhere, from 0 to 0.
    pub fn now(stage: &dyn Stage, settings: &dyn SettingsStore) -> Result<Framing> {
        let caps = stage.capabilities();
        let inverted = inverted(settings)?;
        let along = |axis: Axis| AxisFraming {
            travel: caps
                .axis(axis)
                .map_or(Span { min: 0.0, max: 0.0 }, |a| a.travel),
            inverted: inverted.of(axis),
        };
        Ok(Framing {
            x: along(Axis::X),
            y: along(Axis::Y),
            z: along(Axis::Z),
        })
    }

    /// Its framing along `axis`.
    pub fn of(&self, axis: Axis) -> &AxisFraming {
        match axis {
            Axis::X => &self.x,
            Axis::Y => &self.y,
            Axis::Z => &self.z,
        }
    }
}

/// Which of the stage's axes its frame counts the other way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inverted {
    /// Whether x is.
    pub x: bool,
    /// Whether y is.
    pub y: bool,
    /// Whether z is.
    pub z: bool,
}

impl Inverted {
    /// Whether `axis` is.
    pub fn of(&self, axis: Axis) -> bool {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }
}

/// Which of the stage's axes its frame counts the other way, as `settings` keeps them for
/// [`STAGE_OWNER`], in its `axis_inverted`, in any version: none where they say nothing of
/// an axis, or aren't kept.
pub fn inverted(settings: &dyn SettingsStore) -> Result<Inverted> {
    let Some(stored) = settings.load(&OwnerId::new(STAGE_OWNER)?)? else {
        return Ok(Inverted::default());
    };
    let said = stored.values.get("axis_inverted");
    let of = |axis: &str| {
        said.and_then(|s| s.get(axis))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    Ok(Inverted {
        x: of("x"),
        y: of("y"),
        z: of("z"),
    })
}
