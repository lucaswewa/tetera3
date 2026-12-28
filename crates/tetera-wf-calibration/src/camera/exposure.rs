//! The exposure and gain (ADR-0043, 4 to 7): the bright end of a raw frame set to the
//! settings' level, by the exposure first and then the gain.
//!
//! The run sets the gain to its least, lets the camera's own automatic exposure run once
//! where it has one and the settings allow it, and then measures frame after frame: each
//! frame's bright end, and from it the next exposure, the last times the ratio of the
//! target to the bright end, bounded to [`MOST_CHANGE`] either way. A frame that clips
//! can't say by how much it is too bright, so the exposure comes down by
//! [`CLIPPED_CHANGE`]. Past the longest exposure the gain rises instead, and coming down,
//! the gain falls first.

use super::settings::CameraCalibrationSettings;
use super::take;
use std::time::Duration;
use tetera_ext_api::core::frame::{Channel, PixelFormat};
use tetera_ext_api::core::{Error, ErrorKind, PixelView, Result};
use tetera_ext_api::hal::camera::{Auto, Camera, CameraCapabilities, CameraConfig};
use tetera_ext_api::job::Progress;
use tetera_ext_api::workflow::Context;

/// A bright end at this share of full scale, or above, clips.
pub(crate) const CLIPS: f64 = 0.99;

/// The most the exposure and gain change by from one frame to the next, as a factor.
pub(crate) const MOST_CHANGE: f64 = 16.0;

/// What a frame that clips brings the exposure and gain down by, as a factor.
pub(crate) const CLIPPED_CHANGE: f64 = 4.0;

/// The longest a streaming camera's own automatic exposure is given to settle: a net, for
/// a camera whose run takes several long frames.
pub(crate) const AUTO_NET: Duration = Duration::from_secs(60);

/// What the exposure's frames are measured in, as progress says.
const PHASE: &str = "exposure";

/// Less than this, relatively, two exposures or gains are the same.
const SAME: f64 = 1e-9;

/// Where a frame's bright end sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Measured {
    /// The percentile of its brightest colour's sites, as a share of full scale.
    pub level: f64,
    /// Whether it clips: its bright end at [`CLIPS`] or above.
    pub clipped: bool,
}

/// The bright end of `frame`: the `percentile` of each colour's sites, of a Bayer mosaic's
/// or an RGB frame's, or of a grey frame's pixels, the brightest colour's, as a share of
/// its format's full scale.
pub(crate) fn bright_end(frame: &dyn PixelView, percentile: f64) -> Result<Measured> {
    let layout = *frame.layout();
    let format = layout.format;
    let (per, bits) = match format {
        PixelFormat::Rgb8 | PixelFormat::Rgb16 => (3, format.significant_bits()),
        PixelFormat::Rgba8 => (4, format.significant_bits()),
        PixelFormat::Bayer8 { .. }
        | PixelFormat::Bayer16 { .. }
        | PixelFormat::Mono8
        | PixelFormat::Mono16 { .. } => (1, format.significant_bits()),
        _ => (1, None),
    };
    let bits = bits.ok_or_else(|| {
        Error::invalid_argument(format!(
            "the exposure is set from a camera's own counts, not from {format:?}"
        ))
    })?;
    let full = (1usize << bits) - 1;
    let pattern = format.bayer_pattern();
    let mut histograms = vec![vec![0u32; full + 1]; 3];
    let mut row: Vec<u16> = Vec::with_capacity(layout.width as usize * per);
    for y in 0..layout.height {
        row.clear();
        if format.bytes_per_sample() == 2 {
            row.extend(frame.samples_u16(y));
        } else {
            row.extend(frame.row(0, y).iter().map(|&b| u16::from(b)));
        }
        for x in 0..layout.width as usize {
            if per >= 3 {
                for (c, histogram) in histograms.iter_mut().enumerate() {
                    histogram[usize::from(row[x * per + c]).min(full)] += 1;
                }
            } else {
                let c = match pattern.map(|p| p.channel_at(x as u32, y)) {
                    Some(Channel::Red) => 0,
                    Some(Channel::Blue) => 2,
                    _ => 1,
                };
                histograms[c][usize::from(row[x]).min(full)] += 1;
            }
        }
    }
    let brightest = (histograms.iter())
        .filter_map(|h| at_percentile(h, percentile))
        .max()
        .unwrap_or(0);
    let level = brightest as f64 / full as f64;
    Ok(Measured {
        level,
        clipped: level >= CLIPS,
    })
}

/// The value at `percentile` of `histogram`'s counts: the least that many reach. None for
/// an empty one.
fn at_percentile(histogram: &[u32], percentile: f64) -> Option<usize> {
    let n: u64 = histogram.iter().map(|&c| u64::from(c)).sum();
    if n == 0 {
        return None;
    }
    let rank = ((percentile / 100.0) * n as f64)
        .ceil()
        .clamp(1.0, n as f64) as u64;
    let mut seen = 0u64;
    for (value, &count) in histogram.iter().enumerate() {
        seen += u64::from(count);
        if seen >= rank {
            return Some(value);
        }
    }
    Some(histogram.len() - 1)
}

/// The exposures and gains the run may set, in ms and as factors, each on the camera's own
/// steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Limits {
    /// The shortest exposure.
    pub shortest: f64,
    /// The longest: the settings', or the camera's, whichever is shorter.
    pub longest: f64,
    /// The least gain and the most, for a camera with a gain.
    pub gain: Option<(f64, f64)>,
}

impl Limits {
    /// The limits of `capabilities`, in the mode and format of `config`, the exposure no
    /// longer than `longest_ms`.
    pub(crate) fn of(
        capabilities: &CameraCapabilities,
        config: &CameraConfig,
        longest_ms: f64,
    ) -> Result<Limits> {
        let format = capabilities.mode_format(config).ok_or_else(|| {
            Error::invalid_argument("the camera's mode doesn't give the format it is set to")
        })?;
        let exposures = format.exposure_ms;
        let shortest = exposures.nearest(exposures.span.min);
        let longest = exposures
            .nearest(longest_ms.min(exposures.span.max))
            .max(shortest);
        let gain = (capabilities.gain).map(|g| (g.nearest(g.span.min), g.nearest(g.span.max)));
        Ok(Limits {
            shortest,
            longest,
            gain,
        })
    }
}

/// An exposure, in ms, and a gain, for a camera with one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Setting {
    /// The exposure, in ms.
    pub exposure_ms: f64,
    /// The gain, as a factor.
    pub gain: Option<f64>,
}

/// What the loop does after a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Next {
    /// The bright end is within the tolerance of the target: it is set.
    Settled,
    /// The camera is set so, and another frame measured.
    Set(Setting),
    /// The view is too dark at the longest exposure and the most gain.
    TooDark,
    /// The view is too bright at the shortest exposure and the least gain.
    TooBright,
}

/// What follows a frame measured as `measured`, taken at `now`, within `limits`, for a
/// bright end at `target`, within `tolerance`.
pub(crate) fn next(
    limits: &Limits,
    now: Setting,
    measured: Measured,
    target: f64,
    tolerance: f64,
) -> Next {
    // Within the tolerance, its edge too, whichever way the subtraction rounds.
    if !measured.clipped && (measured.level - target).abs() <= tolerance * (1.0 + SAME) {
        return Next::Settled;
    }
    let ratio = if measured.clipped {
        1.0 / CLIPPED_CHANGE
    } else if measured.level > 0.0 {
        (target / measured.level).clamp(1.0 / MOST_CHANGE, MOST_CHANGE)
    } else {
        MOST_CHANGE
    };
    let (least, most) = limits.gain.unwrap_or((1.0, 1.0));
    let (exposure, gain) = (now.exposure_ms, now.gain.unwrap_or(least));
    let wanted = exposure * gain * ratio;
    let (exposure, gain) = if ratio > 1.0 {
        if at_or_past(exposure, limits.longest) && at_or_past(gain, most) {
            return Next::TooDark;
        }
        // Longer first, at the gain it has; then more gain, past the longest.
        let longer = (wanted / gain).clamp(limits.shortest, limits.longest);
        (longer, (wanted / longer).clamp(least, most))
    } else {
        if at_or_past(limits.shortest, exposure) && at_or_past(least, gain) {
            return Next::TooBright;
        }
        // Less gain first, at the exposure it has; then shorter, at the least.
        let less = (wanted / exposure).clamp(least, most);
        ((wanted / less).clamp(limits.shortest, limits.longest), less)
    };
    Next::Set(Setting {
        exposure_ms: exposure,
        gain: limits.gain.map(|_| gain),
    })
}

/// Whether `value` is at `limit` or past it, upwards.
fn at_or_past(value: f64, limit: f64) -> bool {
    value >= limit * (1.0 - SAME)
}

/// What the exposure was set to, and how.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Settled {
    /// The exposure, as the camera applied it.
    pub exposure: Duration,
    /// The gain, as it applied it; none for a camera without one.
    pub gain: Option<f64>,
    /// Where the bright end sat at them, as a share of full scale.
    pub level: f64,
    /// Whether the camera's own automatic exposure ran first.
    pub camera_auto: bool,
    /// How many frames were measured.
    pub frames: u32,
}

/// Sets `camera`'s exposure and gain as `settings` say, from where they are: the gain to
/// its least, the camera's own automatic exposure once where it has one and the settings
/// allow it, then the loop. Refused, saying what to do, for a view too dark or too bright
/// to set, and as [`ErrorKind::Timeout`] for one that doesn't settle within the settings'
/// `tries`.
pub(crate) fn set(
    ctx: &Context,
    camera: &dyn Camera,
    settings: &CameraCalibrationSettings,
) -> Result<Settled> {
    let capabilities = camera.capabilities();
    let mut config = camera.config();
    let limits = Limits::of(&capabilities, &config, settings.longest_ms)?;
    if let Some((least, _)) = limits.gain {
        config.gain = Some(least);
    }
    let camera_auto = settings.camera_auto && capabilities.exposure_auto.contains(&Auto::Once);
    config.exposure_auto = if camera_auto { Auto::Once } else { Auto::Off };
    camera.configure(&config)?;
    if camera_auto {
        ctx.progress(Progress::new("The camera's own automatic exposure").in_phase(PHASE));
        automatic(ctx, camera, settings.tries)?;
    }
    let mut frames = 0;
    let mut last = None;
    while frames < settings.tries {
        ctx.check()?;
        let frame = take::frame(ctx, camera)?;
        frames += 1;
        let measured = bright_end(&frame, settings.percentile)?;
        last = Some(measured);
        ctx.progress(
            Progress::new(format!(
                "Setting the exposure: the bright end at {:.0} % of full scale",
                100.0 * measured.level
            ))
            .in_phase(PHASE)
            .with_items(u64::from(frames), Some(u64::from(settings.tries))),
        );
        let config = camera.config();
        let now = Setting {
            exposure_ms: config.exposure.as_secs_f64() * 1e3,
            gain: config.gain,
        };
        let settled = Settled {
            exposure: config.exposure,
            gain: config.gain,
            level: measured.level,
            camera_auto,
            frames,
        };
        match next(&limits, now, measured, settings.level, settings.tolerance) {
            Next::Settled => return Ok(settled),
            Next::Set(setting) => {
                let mut wanted = config.clone();
                wanted.exposure = Duration::try_from_secs_f64(setting.exposure_ms / 1e3)
                    .map_err(|e| Error::internal(format!("an exposure of {setting:?}: {e}")))?;
                wanted.gain = setting.gain;
                wanted.exposure_auto = Auto::Off;
                let wanted = capabilities.rounded(&wanted);
                if wanted.exposure == config.exposure && wanted.gain == config.gain {
                    // The camera's steps come no nearer: as near as it can be set.
                    return Ok(settled);
                }
                camera.configure(&wanted)?;
            }
            Next::TooDark => return Err(too_dark(&limits, measured, settings)),
            Next::TooBright => return Err(too_bright(&limits, measured)),
        }
    }
    let level = last.map_or(0.0, |m| 100.0 * m.level);
    Err(Error::timeout(format!(
        "the exposure didn't settle in {} frames: the bright end was last at {level:.0} % of \
         full scale, set for {:.0} %: check that the light is steady and that nothing in the \
         view moves",
        settings.tries,
        100.0 * settings.level
    )))
}

/// Lets the camera's own automatic exposure settle: while it streams, as [`Camera::wait`]
/// waits, within [`AUTO_NET`]; while it doesn't, frame by frame, as a run settles over
/// frames, within `tries` frames. One that doesn't settle is turned off, and the loop sets
/// the exposure from where it left it.
fn automatic(ctx: &Context, camera: &dyn Camera, tries: u32) -> Result<()> {
    if camera.is_streaming() {
        match camera.wait(AUTO_NET, ctx.cancel()) {
            Err(e) if e.kind() != ErrorKind::Timeout => return Err(e),
            _ => {}
        }
    } else {
        for _ in 0..tries {
            if camera.config().exposure_auto != Auto::Once {
                break;
            }
            take::frame(ctx, camera)?;
        }
    }
    let mut config = camera.config();
    if config.exposure_auto == Auto::Once {
        ctx.warn(
            "the camera's own automatic exposure didn't settle: it is turned off, and the \
             calibration sets the exposure from where it left it",
        );
        config.exposure_auto = Auto::Off;
        camera.configure(&config)?;
    }
    Ok(())
}

fn too_dark(limits: &Limits, measured: Measured, settings: &CameraCalibrationSettings) -> Error {
    let gain = match limits.gain {
        Some((_, most)) => format!(", and the most gain, {}", take::shown(most)),
        None => String::new(),
    };
    Error::invalid_argument(format!(
        "the view is too dark: at the longest exposure, {} ms{gain}, its bright end is {:.0} % \
         of full scale, short of {:.0} %: turn the light up, or check that it is on",
        take::shown(limits.longest),
        100.0 * measured.level,
        100.0 * settings.level
    ))
}

fn too_bright(limits: &Limits, measured: Measured) -> Error {
    let clips = if measured.clipped {
        ", and it clips"
    } else {
        ""
    };
    Error::invalid_argument(format!(
        "the view is too bright: at the shortest exposure, {} ms, and the least gain, its \
         bright end is {:.0} % of full scale{clips}: dim the light",
        take::shown(limits.shortest),
        100.0 * measured.level
    ))
}

#[cfg(test)]
mod tests;
