//! The probe: how the image moves for a move of the stage along an axis, so that the range
//! and the backlash need no camera–stage mapping (ADR-0044). Moves double until the image
//! shows one, then moves of that size go on until two in a row agree, each halved where the
//! image can't follow it, so that slack the first moves took up, and a move longer than
//! registration's reach, don't skew it.

use crate::rig::{Rig, Scale, shorter_side, um};
use tetera_ext_api::core::frame::FrameLayout;
use tetera_ext_api::core::{Error, Result, StagePos};
use tetera_ext_api::hal::stage::{Axis, StageReading};
use tetera_imaging::register::{Options, Shift};

/// The share of the image's shorter side a probe move must move the image by, sure, for the
/// moves to stop doubling: or less, as registration's reach allows ([`REACH_USE`]).
pub const PROBE_SHARE: f64 = 0.08;

/// The most times a probe move doubles, each way.
pub const PROBE_DOUBLINGS: u32 = 12;

/// The most moves made to confirm the probe's scale, each way.
pub const PROBE_CONFIRMS: u32 = 8;

/// How near two moves' scales must be to agree: a share of the larger, in the image's
/// pixels for a µm of the stage, and in the way they point.
pub const AGREE: f64 = 0.02;

/// The share of registration's reach a measured move may take, at most: room for the error
/// of the probe's scale, and the stage's.
pub const REACH_USE: f64 = 0.8;

/// What a probe found along an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Probe {
    /// How the image moves for a move along it.
    pub(crate) scale: Scale,
    /// The image's shorter side, in its pixels.
    pub(crate) side_px: f64,
    /// How far registration finds a shift in the image, in its pixels ([`reach_px`]).
    pub(crate) reach_px: f64,
}

impl Probe {
    /// `share` of the image's shorter side, in the stage's µm.
    pub(crate) fn share_um(&self, share: f64) -> f64 {
        self.scale.um(share * self.side_px)
    }

    /// `share` of the image's shorter side, but no more than [`REACH_USE`] of registration's
    /// reach, in the stage's µm: the size of a move to be measured.
    pub(crate) fn measured_um(&self, share: f64) -> f64 {
        let px = (share * self.side_px).min(REACH_USE * self.reach_px);
        self.scale.um(px)
    }
}

/// A move of the stage, and the shift of the image for it.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// The move asked for, µm.
    step: f64,
    /// How far the stage read it moved, µm, signed.
    moved: f64,
    /// The image's shift.
    shift: Shift,
}

/// How the image moves for a move along `axis`, from `start`. Up the axis first: a move of
/// `first_um`, or of a step of the stage's where that is longer, unmeasured, to take up the
/// slack the way the probe goes; then moves measured, from that, doubled until the image moves
/// by [`PROBE_SHARE`] of its shorter side and registration is sure of it; then moves of that
/// size, until two in a row agree ([`AGREE`]), the scale the last's, each halved where
/// registration isn't sure of it. Down the axis, if nothing up it shows, as the stage may
/// start at an end. Each way starts from `start`. Refused, saying what it saw, if neither way
/// shows.
pub(crate) fn probe(rig: &Rig, axis: Axis, start: StagePos, first_um: f64) -> Result<Probe> {
    // A move shorter than a step may not move the stage at all: grblHAL's simulator steps
    // 4 µm, and the probe's 2 µm moves left it where it was, so that neither way showed.
    let first_um = first_um.max(rig.step_um());
    let mut seen = Vec::new();
    for way in [1.0, -1.0] {
        match probe_way(rig, axis, start, first_um, way)? {
            Ok(probe) => return Ok(probe),
            Err(last) => seen.push((way, last)),
        }
    }
    let said: Vec<String> = (seen.iter())
        .map(|(way, last)| {
            let towards = if *way > 0.0 { "up" } else { "down" };
            match last {
                Some(s) => format!(
                    "{towards}, a move of {} moved it {:.1} pixels, its ratio {:.2}",
                    um(s.step),
                    length(&s.shift),
                    s.shift.ratio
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

/// The probe `way` along `axis`, 1 up it and −1 down it: what it found, or what its last
/// move showed.
fn probe_way(
    rig: &Rig,
    axis: Axis,
    start: StagePos,
    first_um: f64,
    way: f64,
) -> Result<std::result::Result<Probe, Option<Seen>>> {
    rig.move_to(start)?;
    let from = rig.move_by(axis, way * first_um)?;
    let before = rig.frame()?;
    let side_px = shorter_side(&before);
    let reach = reach_px(before.layout());
    let enough = (PROBE_SHARE * side_px).min(REACH_USE / 2.0 * reach);
    let mut walk = Walk {
        rig,
        axis,
        way,
        from,
        before,
    };
    let mut step = first_um;
    let mut last = None;
    let mut found = None;
    for _ in 0..PROBE_DOUBLINGS {
        let Some(seen) = walk.step(step)? else {
            return Ok(Err(last));
        };
        last = Some(seen);
        if seen.shift.is_sure() && length(&seen.shift) >= enough {
            found = Some(seen);
            break;
        }
        step *= 2.0;
    }
    let Some(mut previous) = found else {
        return Ok(Err(last));
    };
    for _ in 0..PROBE_CONFIRMS {
        let Some(seen) = walk.step(step)? else {
            break;
        };
        last = Some(seen);
        if !seen.shift.is_sure() {
            // Too far for registration to follow, now that the slack is taken up.
            step /= 2.0;
            continue;
        }
        if length(&seen.shift) >= enough / 4.0 && agree(&previous, &seen) {
            return Ok(Ok(Probe {
                scale: scale(&seen.shift, seen.moved),
                side_px,
                reach_px: reach,
            }));
        }
        previous = seen;
    }
    Ok(Err(last))
}

/// The probe's walk along an axis, each move registered against the frame before it.
struct Walk<'r, 'a> {
    rig: &'r Rig<'a>,
    axis: Axis,
    way: f64,
    from: StageReading,
    before: tetera_ext_api::core::Frame,
}

impl Walk<'_, '_> {
    /// A move of `step` µm the walk's way, and the image's shift for it: none if the stage
    /// moved less than half of it, held at a limit.
    fn step(&mut self, step: f64) -> Result<Option<Seen>> {
        let to = self.rig.move_by(self.axis, self.way * step)?;
        let moved = self.axis.of(&to.position).0 - self.axis.of(&self.from.position).0;
        if moved.abs() < step / 2.0 {
            return Ok(None);
        }
        let after = self.rig.frame()?;
        let shift = self.rig.shift(&self.before, &after)?;
        (self.before, self.from) = (after, to);
        Ok(Some(Seen { step, moved, shift }))
    }
}

/// Whether `a` and `b` agree: the image moving as far for a µm of the stage, and the same
/// way, each to [`AGREE`].
fn agree(a: &Seen, b: &Seen) -> bool {
    let (a, b) = (scale(&a.shift, a.moved), scale(&b.shift, b.moved));
    let far = (a.px_per_um - b.px_per_um).abs() <= AGREE * a.px_per_um.max(b.px_per_um);
    let along = a.way.0 * b.way.0 + a.way.1 * b.way.1;
    far && along >= 1.0 - AGREE
}

/// How far registration, with its default options, finds a shift in a frame of `layout`, in
/// the frame's own pixels: a quarter of its square, to which it bins the frame's grey plane,
/// a mosaic's plane half its sites each way (ADR-0040, `tetera_imaging::register`).
pub(crate) fn reach_px(layout: &FrameLayout) -> f64 {
    let tile = if layout.format.bayer_pattern().is_some() {
        2
    } else {
        1
    };
    let shorter = (layout.width.min(layout.height) / tile).max(1);
    let size = Options::default().size;
    let (square, bin) = if shorter >= size {
        (size, shorter / size)
    } else {
        (1 << shorter.ilog2(), 1)
    };
    f64::from(square / 4 * bin * tile)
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
    use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};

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

    #[test]
    fn two_moves_agree_if_the_image_moves_as_far_for_each_and_the_same_way() {
        let seen = |x, y, moved| Seen {
            step: moved,
            moved,
            shift: shift(x, y),
        };
        let full = seen(-40.0, 30.0, 20.0);
        assert!(
            agree(&full, &seen(-20.0, 15.0, 10.0)),
            "half as far, half the move"
        );
        assert!(agree(&full, &seen(-40.4, 30.3, 20.0)), "1 % off");
        // A move that slack ate part of moves the image less for each µm.
        assert!(!agree(&full, &seen(-30.0, 22.5, 20.0)), "a quarter short");
        assert!(!agree(&full, &seen(-30.0, 40.0, 20.0)), "another way");
        let still = Seen {
            shift: shift(0.0, 0.0),
            ..full
        };
        assert!(!agree(&full, &still), "no shift");
    }

    #[test]
    fn registrations_reach_is_a_quarter_of_its_square_in_the_frames_own_pixels() {
        let layout = |format, width, height| FrameLayout::new(format, width, height).unwrap();
        let mosaic = PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap();
        // The simulator's 1,600 × 1,200 sites: a plane of 800 × 600, binned by 2 to fit the
        // square of 256, so 64 of its pixels, 256 sites.
        assert_eq!(reach_px(&layout(mosaic, 1_600, 1_200)), 256.0);
        // 512 × 512 sites: a plane of 256, the square itself: 128 sites.
        assert_eq!(reach_px(&layout(mosaic, 512, 512)), 128.0);
        // 1,280 × 960 sites: a plane of 480, binned by 1: 128 sites, under 15 % of 960.
        assert_eq!(reach_px(&layout(mosaic, 1_280, 960)), 128.0);
        // A grey sensor of 2,464 × 2,056, the Alvium's: binned by 8, so 512 pixels.
        let grey = PixelFormat::mono16(12).unwrap();
        assert_eq!(reach_px(&layout(grey, 2_464, 2_056)), 512.0);
        // A plane smaller than the square, 160 × 120, takes the largest power of two it
        // holds, 64: a quarter of it, 16 of its pixels, is 32 sites.
        assert_eq!(reach_px(&layout(mosaic, 320, 240)), 32.0);
    }
}
