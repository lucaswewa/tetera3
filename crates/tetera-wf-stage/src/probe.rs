//! The probe: how the image moves for a move of the stage along an axis, measured by a move
//! that doubles until the image shows it, so that the range and the backlash need no
//! camera–stage mapping (ADR-0044).

use crate::rig::{Rig, Scale, shorter_side, um};
use tetera_ext_api::core::{Error, Result, StagePos};
use tetera_ext_api::hal::stage::Axis;
use tetera_imaging::register::Shift;

/// The share of the image's shorter side a probe move must move the image by, sure, for its
/// shift to size the steps.
pub const PROBE_SHARE: f64 = 0.03;

/// The most times a probe move doubles, each way.
pub const PROBE_DOUBLINGS: u32 = 12;

/// What a probe found along an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Probe {
    /// How the image moves for a move along it.
    pub(crate) scale: Scale,
    /// The image's shorter side, in its pixels.
    pub(crate) side_px: f64,
}

impl Probe {
    /// `share` of the image's shorter side, in the stage's µm.
    pub(crate) fn share_um(&self, share: f64) -> f64 {
        self.scale.um(share * self.side_px)
    }
}

/// How the image moves for a move along `axis`, from `start`: a move of `first_um` up the
/// axis, unmeasured, to take up the slack the way the probe goes; then a move measured, from
/// `first_um`, doubled until the image moves by [`PROBE_SHARE`] of its shorter side and
/// registration is sure of it; then the same move once more, its shift the scale, the slack
/// surely taken up. Down the axis, if nothing up it shows, as the stage may start at an end.
/// Each way starts from `start`. Refused, saying what it saw, if neither way shows.
pub(crate) fn probe(rig: &Rig, axis: Axis, start: StagePos, first_um: f64) -> Result<Probe> {
    let mut seen = Vec::new();
    for way in [1.0, -1.0] {
        rig.move_to(start)?;
        let mut from = rig.move_by(axis, way * first_um)?;
        let mut before = rig.frame()?;
        let side_px = shorter_side(&before);
        let enough = PROBE_SHARE * side_px;
        let mut step = first_um;
        let mut last: Option<(f64, Shift)> = None;
        for _ in 0..PROBE_DOUBLINGS {
            let to = rig.move_by(axis, way * step)?;
            let moved = axis.of(&to.position).0 - axis.of(&from.position).0;
            if moved.abs() < step / 2.0 {
                // Held at a limit: no further this way.
                break;
            }
            let after = rig.frame()?;
            let shift = rig.shift(&before, &after)?;
            last = Some((step, shift));
            if shift.is_sure() && length(&shift) >= enough {
                let again = rig.move_by(axis, way * step)?;
                let again_moved = axis.of(&again.position).0 - axis.of(&to.position).0;
                let frame = rig.frame()?;
                let second = rig.shift(&after, &frame)?;
                let refined = second.is_sure()
                    && length(&second) >= enough
                    && again_moved.abs() >= step / 2.0;
                let (shift, moved) = if refined {
                    (second, again_moved)
                } else {
                    (shift, moved)
                };
                return Ok(Probe {
                    scale: scale(&shift, moved),
                    side_px,
                });
            }
            (before, from) = (after, to);
            step *= 2.0;
        }
        seen.push((way, last));
    }
    let said: Vec<String> = (seen.iter())
        .map(|(way, last)| {
            let towards = if *way > 0.0 { "up" } else { "down" };
            match last {
                Some((step, shift)) => format!(
                    "{towards}, a move of {} moved it {:.1} pixels, its ratio {:.2}",
                    um(*step),
                    length(shift),
                    shift.ratio
                ),
                None => format!("{towards}, the stage couldn't move"),
            }
        })
        .collect();
    Err(Error::invalid_argument(format!(
        "no move along {} showed in the image, either way ({}): check that the view has \
         detail, in focus, and that the stage moves",
        axis.name(),
        said.join("; ")
    )))
}

/// The scale a shift of the image of `shift` gives for a move of `moved` µm, signed.
fn scale(shift: &Shift, moved: f64) -> Scale {
    let px = length(shift);
    let sign = moved.signum();
    Scale {
        px_per_um: px / moved.abs(),
        way: (sign * shift.x / px, sign * shift.y / px),
    }
}

/// How far a shift moved the image, in its pixels.
fn length(shift: &Shift) -> f64 {
    shift.x.hypot(shift.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift(x: f64, y: f64) -> Shift {
        Shift {
            x,
            y,
            peak: 1.0,
            ratio: 10.0,
        }
    }

    #[test]
    fn a_probes_shift_scales_and_points_the_way_up_the_axis() {
        // Up the axis by 20 µm moved the image 40 pixels left and 30 down.
        let up = scale(&shift(-40.0, 30.0), 20.0);
        assert!((up.px_per_um - 2.5).abs() < 1e-12, "{up:?}");
        assert!((up.way.0 + 0.8).abs() < 1e-12 && (up.way.1 - 0.6).abs() < 1e-12);
        // Down it, the image moves the other way: the same scale, the same way up.
        let down = scale(&shift(40.0, -30.0), -20.0);
        assert_eq!(down, up);
        // A shift along the way is the move, in µm; across it, nothing.
        let moved = shift(-8.0, 6.0);
        assert!((up.along(&moved) - 4.0).abs() < 1e-12);
        assert!(up.across(&moved).abs() < 1e-12);
        let aside = shift(6.0, 8.0);
        assert!(up.along(&aside).abs() < 1e-12);
        assert!((up.across(&aside).abs() - 4.0).abs() < 1e-12);
    }
}
