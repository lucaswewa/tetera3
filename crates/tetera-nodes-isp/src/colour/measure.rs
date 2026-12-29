//! What the white balance's and the colour matrix's runs share: a colour camera, its light
//! on, its exposure set where a part of its frames is lit to a share of full scale, and each
//! colour's light and offset from frames at two exposures.
//!
//! **Two exposures, and no dark.** A sensor's sample is its offset, the same at any exposure,
//! and its light, in proportion to the exposure, below full scale. So each colour's mean at
//! an exposure and again at about half of it gives both: its light, as counts a ms, from the
//! two means' difference, and its offset, where the line through them meets no exposure. A
//! run needs no dark of its exposure, which the set may not have, and the light needn't be
//! switched off for one. The sensor's dark current goes in with the light, as at the short
//! exposures of a lit view it is a small part of it.

use crate::dark::frames::{self, Borrowed, Colours, Frames, averaged};
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::hal::camera::{Auto, Camera, CameraConfig};
use tetera_ext_api::job::Progress;
use tetera_ext_api::node::Value;
use tetera_ext_api::workflow::Context;

/// The brightest colour's mean where a run measures, offset and all, a share of full scale:
/// within it, or the exposure is set first.
pub const LEVEL: (f64, f64) = (0.45, 0.8);

/// The level an exposure set for a run aims at.
pub const AIM: f64 = 0.6;

/// A sample this near full scale is saturated, a share of it.
pub const SATURATION: f64 = 0.995;

/// The share of the samples a run measures that may be saturated.
pub const SATURATED: f64 = 0.001;

/// The second exposure, a share of the first.
pub const HALF: f64 = 0.5;

/// Exposures tried before the level is taken as unsteady.
const TRIES: usize = 12;

/// A level this near full scale says nothing of how far over it the light is, a share.
const NEAR_FULL: f64 = 0.95;

/// `d` in ms.
pub(crate) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Refused, saying so, unless the camera as `config` sets it gives colours: a Bayer mosaic or
/// RGB, and not grey, as a monochrome camera's are; or while it balances its own colours
/// frame by frame, which would move under the run.
pub(crate) fn colour_camera(config: &CameraConfig, what: &str) -> Result<()> {
    match config.format {
        PixelFormat::Bayer8 { .. }
        | PixelFormat::Bayer16 { .. }
        | PixelFormat::Rgb8
        | PixelFormat::Rgb16 => {}
        PixelFormat::Mono8 | PixelFormat::Mono16 { .. } => {
            return Err(Error::invalid_argument(format!(
                "{what} is for a colour camera, and this one gives grey frames, {:?}: a \
                 monochrome camera has no colours to balance",
                config.format
            )));
        }
        other => {
            return Err(Error::invalid_argument(format!(
                "{what} takes a camera's Bayer mosaics or RGB, not {other:?}"
            )));
        }
    }
    if config.white_balance_auto == Auto::Continuous {
        return Err(Error::invalid_argument(format!(
            "the camera balances its own colours frame by frame: turn its white balance's \
             automatic setting off, and run {what} again"
        )));
    }
    Ok(())
}

/// Refused while the instrument's light is off, every channel of it: `what` needs it on. A
/// light the instrument doesn't drive is judged by the frames alone.
pub(crate) fn light_on(ctx: &Context, what: &str) -> Result<()> {
    let Ok(light) = ctx.illumination() else {
        return Ok(());
    };
    let channels = light.capabilities().channels;
    for channel in &channels {
        if light.state(&channel.name)?.on {
            return Ok(());
        }
    }
    match channels.is_empty() {
        true => Ok(()),
        false => Err(Error::invalid_argument(format!(
            "the light is off, and {what} needs it on: switch it on, and run it again"
        ))),
    }
}

/// Where in a frame a run measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Region {
    /// The whole frame.
    Whole,
    /// A square about its middle, `half` pixels, or a mosaic's sites, either way of it.
    Middle {
        /// Its half side.
        half: usize,
    },
}

impl Region {
    /// Its pixels across and down, `x0..x1` and `y0..y1`, in a frame of `colours`.
    fn bounds(self, colours: &Colours) -> ((usize, usize), (usize, usize)) {
        let (w, h) = (colours.width, colours.height);
        match self {
            Region::Whole => ((0, w), (0, h)),
            Region::Middle { half } => {
                let (x, y) = (w / 2, h / 2);
                let span = |c: usize, n: usize| (c.saturating_sub(half), (c + half).min(n));
                (span(x, w), span(y, h))
            }
        }
    }

    /// Each colour's mean of `values`, a frame of `colours`, in it: red's, green's and
    /// blue's.
    pub(crate) fn means(self, colours: &Colours, values: &[f64]) -> [f64; 3] {
        let (x, y) = self.bounds(colours);
        let means = colours.means(values, x, y);
        std::array::from_fn(|c| means.get(c).copied().unwrap_or(0.0))
    }

    /// The share of `values`, a frame of `colours`, in it at [`SATURATION`] of `full` or
    /// above.
    fn saturated(self, colours: &Colours, values: &[f64], full: f64) -> f64 {
        let ((x0, x1), (y0, y1)) = self.bounds(colours);
        let row = colours.width * colours.channels;
        let (mut saturated, mut all) = (0usize, 0usize);
        for y in y0..y1 {
            let samples = &values[y * row + x0 * colours.channels..y * row + x1 * colours.channels];
            saturated += samples.iter().filter(|v| **v >= SATURATION * full).count();
            all += samples.len();
        }
        saturated as f64 / all.max(1) as f64
    }
}

/// What a run measures, for what it says: where in the frame, of what, and for what.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Measuring<'a> {
    /// Where.
    pub(crate) region: Region,
    /// What it sees there, such as "the empty view".
    pub(crate) seen: &'a str,
    /// What the run is, such as "a white balance".
    pub(crate) what: &'a str,
    /// What to change, where the light is too dim.
    pub(crate) brighter: &'a str,
}

/// How lit `frame` is where `measuring` measures: its brightest colour's mean there, a share
/// of `full`; with the colour's name.
fn level(frame: &Value, measuring: &Measuring<'_>, full: f64) -> Result<(f64, &'static str)> {
    let colours = Colours::of(frame)?;
    let means = measuring.region.means(&colours, &frames::values(frame)?);
    let (mut at, mut most) = (0, f64::MIN);
    for (c, m) in means.iter().enumerate() {
        if *m > most {
            (at, most) = (c, *m);
        }
    }
    let name = colours.names.get(at).copied().unwrap_or("grey");
    Ok((most / full, name))
}

/// The camera set to a run's exposure: its own where the brightest colour where `measuring`
/// measures is within [`LEVEL`], else set toward [`AIM`] within its range, a frame at a
/// time. A sensor is linear below full scale, so once two frames are below [`NEAR_FULL`], the
/// next exposure is on the line through them, which also says where the camera's longest
/// exposure would leave the level; a frame near full scale says nothing of how far over it
/// is, so the next is an eighth of its exposure. Its configuration, and its first frame there.
/// Refused, saying what to change, where the light is too dim for the camera's longest
/// exposure, or too bright at its shortest, or where too much of what it measures saturates.
pub(crate) fn expose(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    borrowed: &Borrowed,
    full: f64,
    measuring: &Measuring<'_>,
) -> Result<(CameraConfig, Value)> {
    let capabilities = camera.capabilities();
    let found = borrowed.found().clone();
    let mode = capabilities.mode(found.mode)?;
    let format = mode
        .format(found.format)
        .ok_or_else(|| Error::internal("the camera's format has no exposures"))?;
    let span = format.exposure_ms.span;
    let (shortest, longest) = (span.min, span.max);
    let mut exposure = found.exposure;
    let gain = found.frame_gain();
    let said = |level: f64, colour: &str, at: String| {
        format!(
            "{}'s brightest colour, {colour}, is at {:.1} % of full scale {at}: {} needs {:.0} \
             to {:.0} %",
            measuring.seen,
            100.0 * level,
            measuring.what,
            100.0 * LEVEL.0,
            100.0 * LEVEL.1
        )
    };
    // The last frame below full scale: its exposure, ms, and its level.
    let mut below: Option<(f64, f64)> = None;
    for _ in 0..TRIES {
        ctx.check()?;
        let config = borrowed.set(exposure, gain)?;
        let e = ms(config.exposure);
        ctx.progress(Progress::new(format!("Setting the exposure: {e} ms")));
        let frame = Frames::from_now(ctx, &**camera)?.next()?;
        let (level, colour) = level(&frame, measuring, full)?;
        if (LEVEL.0..=LEVEL.1).contains(&level) {
            unsaturated(&frame, full, measuring)?;
            return Ok((config, frame));
        }
        let dim = |at: String| {
            Error::invalid_argument(format!(
                "{}; {}, and run it again",
                said(level, colour, at),
                measuring.brighter
            ))
        };
        let wanted = match below {
            _ if level >= NEAR_FULL => e / 8.0,
            Some((e0, l0)) if (e - e0).abs() > 1e-9 * e.max(1.0) => {
                let rate = (level - l0) / (e - e0);
                let offset = level - rate * e;
                let at_longest = offset + rate * longest;
                if level < LEVEL.0 && at_longest < LEVEL.0 {
                    return Err(dim(format!(
                        "at {e} ms, and would be at {:.1} % at the camera's longest exposure, \
                         {longest} ms",
                        100.0 * at_longest.max(0.0)
                    )));
                }
                match rate > 0.0 {
                    true => (AIM - offset) / rate,
                    false => e / 8.0,
                }
            }
            _ => e * AIM / level.max(1e-4),
        };
        if level < NEAR_FULL {
            below = Some((e, level));
        }
        let wanted = wanted.clamp(shortest.max(1e-3), longest);
        let next = format.nearest_exposure(Duration::from_secs_f64(wanted / 1e3));
        if (ms(next) - e).abs() <= 1e-9 * e.max(1.0) {
            return Err(match level < LEVEL.0 {
                true => dim(format!("at the camera's longest exposure, {e} ms")),
                false => Error::invalid_argument(format!(
                    "{}; lower the light, and run it again",
                    said(
                        level,
                        colour,
                        format!("at the camera's shortest exposure, {e} ms")
                    )
                )),
            });
        }
        exposure = next;
    }
    Err(Error::invalid_argument(format!(
        "{}'s level didn't settle within {:.0} to {:.0} % of full scale in {TRIES} exposures: \
         keep the light steady, and run {} again",
        measuring.seen,
        100.0 * LEVEL.0,
        100.0 * LEVEL.1,
        measuring.what
    )))
}

/// Refused if more than [`SATURATED`] of `frame`'s samples where `measuring` measures are
/// saturated.
pub(crate) fn unsaturated(frame: &Value, full: f64, measuring: &Measuring<'_>) -> Result<()> {
    let colours = Colours::of(frame)?;
    let share = (measuring.region).saturated(&colours, &frames::values(frame)?, full);
    if share > SATURATED {
        return Err(Error::invalid_argument(format!(
            "{:.2} % of {}'s samples are saturated, and {} allows {:.1} %: lower the light, or \
             even it, and run it again",
            100.0 * share,
            measuring.seen,
            measuring.what,
            100.0 * SATURATED
        )));
    }
    Ok(())
}

/// Each colour's light and offset where a run measures, from frames at two exposures.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rates {
    /// The two exposures, ms, as the camera took them.
    pub(crate) exposures_ms: [f64; 2],
    /// Each colour's mean at each, counts.
    pub(crate) means: [[f64; 3]; 2],
    /// Each colour's light, counts a ms.
    pub(crate) rates: [f64; 3],
    /// Each colour's offset, counts: its mean at no exposure.
    pub(crate) offsets: [f64; 3],
}

/// Each colour's light and offset where `measuring` measures: `n` frames averaged at the
/// exposure `config` sets, and `n` more at [`HALF`] of it, the camera left there. Refused if
/// the camera can't take a shorter exposure.
pub(crate) fn rates(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    borrowed: &Borrowed,
    config: &CameraConfig,
    n: u32,
    measuring: &Measuring<'_>,
) -> Result<Rates> {
    let said = |k: u64| {
        let p = Progress::new(format!("Frames for {}", measuring.what));
        ctx.progress(p.with_items(k, Some(2 * u64::from(n))));
    };
    let gain = config.frame_gain();
    let first = averaged(ctx, camera, n, &said)?;
    let colours = Colours::of(first.first())?;
    let m1 = measuring.region.means(&colours, &first.means());
    let capabilities = camera.capabilities();
    let mode = capabilities.mode(config.mode)?;
    let format = mode
        .format(config.format)
        .ok_or_else(|| Error::internal("the camera's format has no exposures"))?;
    let e1 = ms(config.exposure);
    let half = format.nearest_exposure(Duration::from_secs_f64(HALF * e1 / 1e3));
    let second = borrowed.set(half, gain)?;
    let e2 = ms(second.exposure);
    if e2 >= 0.9 * e1 {
        return Err(Error::invalid_argument(format!(
            "{} takes frames at an exposure and again at about half of it, and the camera's \
             shortest exposure, {} ms, is about its {e1} ms: dim the light, and run it again",
            measuring.what, format.exposure_ms.span.min
        )));
    }
    let later = averaged(ctx, camera, n, |k| said(u64::from(n) + k))?;
    let m2 = measuring.region.means(&colours, &later.means());
    let rates: [f64; 3] = std::array::from_fn(|c| (m1[c] - m2[c]) / (e1 - e2));
    let offsets = std::array::from_fn(|c| m1[c] - rates[c] * e1);
    Ok(Rates {
        exposures_ms: [e1, e2],
        means: [m1, m2],
        rates,
        offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::BayerPattern;
    use tetera_ext_api::node::{Channels, Image, Mosaic, Sites};

    #[test]
    fn a_region_is_the_whole_frame_or_a_square_about_its_middle() {
        // An 8 × 6 RGGB mosaic: red 10, greens 20, blue 30; its middle 4 × 2 brighter by 100.
        let mut sites = Vec::new();
        for y in 0..6u32 {
            for x in 0..8u32 {
                let base = match (x % 2, y % 2) {
                    (0, 0) => 10u16,
                    (1, 1) => 30,
                    _ => 20,
                };
                let middle = (2..6).contains(&x) && (2..4).contains(&y);
                sites.push(base + if middle { 100 } else { 0 });
            }
        }
        let sites = Image::new(8, 6, Channels::One, sites).unwrap();
        let frame = Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites)).unwrap());
        let colours = Colours::of(&frame).unwrap();
        let values = frames::values(&frame).unwrap();
        assert_eq!(
            Region::Middle { half: 2 }.bounds(&colours),
            ((2, 6), (1, 5))
        );
        let whole = Region::Whole.means(&colours, &values);
        assert!(whole[0] > 10.0 && whole[0] < 110.0, "{whole:?}");
        let middle = Region::Middle { half: 1 }.means(&colours, &values);
        assert_eq!(middle, [110.0, 120.0, 130.0]);
        let saturated = Region::Middle { half: 1 }.saturated(&colours, &values, 110.0);
        assert_eq!(saturated, 1.0, "every sample of the middle at 110 or more");
        assert_eq!(Region::Whole.saturated(&colours, &values, 4_095.0), 0.0);
    }

    #[test]
    fn a_monochrome_camera_or_one_balancing_itself_is_refused() {
        let camera = tetera_ext_api::hal::fake::FakeCamera::new(
            Arc::new(tetera_ext_api::core::ManualClock::default()),
            30.0,
        );
        let mut config = camera.config();
        assert!(colour_camera(&config, "a white balance").is_ok());
        config.format = PixelFormat::Mono8;
        let refused = colour_camera(&config, "a white balance").unwrap_err();
        assert!(
            refused.message().contains("is for a colour camera"),
            "{refused}"
        );
        config.format = PixelFormat::Rgb8;
        config.white_balance_auto = Auto::Continuous;
        let refused = colour_camera(&config, "a white balance").unwrap_err();
        assert!(
            refused.message().contains("balances its own colours"),
            "{refused}"
        );
    }
}
