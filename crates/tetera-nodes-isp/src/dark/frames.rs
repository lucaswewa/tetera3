//! What the dark's and the flat's runs share: the camera set for a run and put back as the
//! run found it, whatever happens; its frames, the preview's while it streams, else snapped;
//! frames averaged sample by sample; and each sample's colour.

use crate::Now;
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Error, ErrorKind, Frame, MonoTime, Result};
use tetera_ext_api::hal::camera::{Auto, Camera, CameraConfig};
use tetera_ext_api::node::{AnyImage, Channels, Image, Mosaic, Raster, Sample, Sites, Value};
use tetera_ext_api::workflow::Context;

/// How long a wait for a frame allows beyond two of the camera's frame times, for a loaded
/// machine.
pub(crate) const SLACK: Duration = Duration::from_secs(10);

/// The camera's setup, exposure and gain now, through the objective in place: what a run
/// records its masters for, as the ISP's steps look them up.
pub(crate) fn now(ctx: &Context, camera: &dyn Camera) -> Result<Now> {
    let objective = crate::in_place(ctx.objective().ok().map(|t| &**t));
    Now::of(
        &camera.capabilities(),
        &camera.config(),
        objective.as_deref(),
    )
}

/// The largest value a sample of a frame of `format` holds, refused for a format the ISP
/// doesn't correct.
pub(crate) fn full_scale(format: PixelFormat) -> Result<f64> {
    let bits = match format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Mono8 | PixelFormat::Rgb8 => 8,
        PixelFormat::Bayer16 {
            significant_bits, ..
        }
        | PixelFormat::Mono16 { significant_bits } => significant_bits,
        PixelFormat::Rgb16 => 16,
        other => {
            return Err(Error::invalid_argument(format!(
                "the ISP corrects Bayer mosaics, grey and RGB, of bytes or words, not {other:?}"
            )));
        }
    };
    Ok(f64::from((1u32 << bits.clamp(1, 16)) - 1))
}

/// The camera as a run found it, put back so once the run ends, however it ends.
pub(crate) struct Borrowed {
    camera: Arc<dyn Camera>,
    found: CameraConfig,
}

impl Borrowed {
    /// `camera`, as it is set now.
    pub(crate) fn new(camera: Arc<dyn Camera>) -> Self {
        let found = camera.config();
        Self { camera, found }
    }

    /// How the run found it.
    pub(crate) fn found(&self) -> &CameraConfig {
        &self.found
    }

    /// The camera set to `exposure` and, where it has a gain, `gain`, its automatic exposure
    /// off: its configuration as it took it, the exposure rounded to its step.
    pub(crate) fn set(&self, exposure: Duration, gain: f64) -> Result<CameraConfig> {
        let mut config = self.camera.config();
        config.exposure = exposure;
        config.exposure_auto = Auto::Off;
        if config.gain.is_some() || gain != 1.0 {
            config.gain = Some(gain);
        }
        self.camera.configure(&config)?;
        Ok(self.camera.config())
    }
}

impl Drop for Borrowed {
    fn drop(&mut self) {
        if let Err(e) = self.camera.configure(&self.found) {
            tracing::warn!(error = %e, "the camera couldn't be set back as the run found it");
        }
    }
}

/// Frames of the camera as it is set: the preview's while it streams, each exposed after the
/// one before and after the camera was set; snapped while it doesn't.
pub(crate) struct Frames<'a, 'c> {
    ctx: &'a Context<'c>,
    streaming: bool,
    since: MonoTime,
    wait: Duration,
}

impl<'a, 'c> Frames<'a, 'c> {
    /// Frames of `camera` exposed from now on, as it is set now.
    pub(crate) fn from_now(ctx: &'a Context<'c>, camera: &dyn Camera) -> Result<Self> {
        let frame_time = camera.capabilities().frame_time(&camera.config())?;
        Ok(Self {
            ctx,
            streaming: camera.is_streaming(),
            since: ctx.now(),
            wait: frame_time.saturating_mul(2).saturating_add(SLACK),
        })
    }

    /// The next frame, as a value: a frame of a kind the ISP doesn't correct refused.
    pub(crate) fn next(&mut self) -> Result<Value> {
        let frame = self.frame()?;
        Value::from_frame(&frame)
    }

    /// The next frame.
    fn frame(&mut self) -> Result<Frame> {
        if !self.streaming {
            return waited(self.ctx, self.ctx.snap(self.wait));
        }
        let frame = waited(self.ctx, self.ctx.latest_frame(self.since, self.wait))?;
        let start = frame.meta().exposure_start.mono;
        self.since = start.checked_add(Duration::from_nanos(1)).unwrap_or(start);
        Ok(frame)
    }
}

/// `n` frames of `camera` as it is set now, averaged, `step` told each frame's count.
pub(crate) fn averaged(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    n: u32,
    mut step: impl FnMut(u64),
) -> Result<Stack> {
    let mut frames = Frames::from_now(ctx, &**camera)?;
    let mut stack = Stack::new(frames.next()?)?;
    step(1);
    for k in 1..n {
        ctx.check()?;
        stack.add(&frames.next()?)?;
        step(u64::from(k) + 1);
    }
    Ok(stack)
}

/// `result`, of a wait given the job's cancel: if the cancel ended it, the job's error,
/// saying why.
pub(crate) fn waited<T>(ctx: &Context, result: Result<T>) -> Result<T> {
    match result {
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(ctx.check().err().unwrap_or(e)),
        result => result,
    }
}

/// Frames summed sample by sample, for their mean.
pub(crate) struct Stack {
    first: Value,
    raster: Raster,
    sums: Vec<u32>,
    frames: u32,
}

impl Stack {
    /// A stack of `first` alone.
    pub(crate) fn new(first: Value) -> Result<Stack> {
        let raster = first
            .raster()
            .filter(|_| !first.on_gpu())
            .ok_or_else(|| Error::internal("a stack of frames on the host"))?;
        let mut sums = Vec::new();
        each(&first, |v| sums.push(v))?;
        Ok(Stack {
            first,
            raster,
            sums,
            frames: 1,
        })
    }

    /// `frame` added: refused unless it is of the first's raster.
    pub(crate) fn add(&mut self, frame: &Value) -> Result<()> {
        if frame.raster() != Some(self.raster) {
            return Err(Error::hardware(
                "the camera's frames changed their size or kind during the run: take it again",
            ));
        }
        let mut k = 0;
        each(frame, |v| {
            self.sums[k] += v;
            k += 1;
        })?;
        self.frames += 1;
        Ok(())
    }

    /// The first frame.
    pub(crate) fn first(&self) -> &Value {
        &self.first
    }

    /// How many frames it holds.
    pub(crate) fn frames(&self) -> u32 {
        self.frames
    }

    /// Their mean, sample by sample.
    pub(crate) fn means(&self) -> Vec<f64> {
        let n = f64::from(self.frames);
        self.sums.iter().map(|s| f64::from(*s) / n).collect()
    }

    /// Their mean, rounded halves up, as the frames' own kind.
    pub(crate) fn mean(&self) -> Result<Value> {
        let (n, half) = (self.frames, self.frames / 2);
        let values = self.sums.iter().map(|s| (s + half) / n);
        like(&self.first, values)
    }
}

/// `values`, one a sample, in the kind of `like`: a mosaic of its pattern and bits, or an
/// image of its channels, each value clamped to the largest its samples hold.
pub(crate) fn like(like: &Value, values: impl Iterator<Item = u32>) -> Result<Value> {
    let raster = like
        .raster()
        .ok_or_else(|| Error::internal("a raster's kind"))?;
    let (w, h) = (raster.width, raster.height);
    let bytes = |values: &mut dyn Iterator<Item = u32>| -> Vec<u8> {
        values.map(|v| v.min(255) as u8).collect()
    };
    let words = |values: &mut dyn Iterator<Item = u32>| -> Vec<u16> {
        values.map(|v| v.min(65_535) as u16).collect()
    };
    let mut values = values;
    match like {
        Value::Raw(mosaic) => {
            let sites = match mosaic.sites() {
                Sites::U8(_) => Sites::from(Image::new(w, h, Channels::One, bytes(&mut values))?),
                Sites::U16(_) => Sites::from(Image::new(w, h, Channels::One, words(&mut values))?),
            };
            Mosaic::new(mosaic.pattern(), mosaic.significant_bits(), sites).map(Value::Raw)
        }
        Value::Image(AnyImage::U8(image)) => {
            Ok(Image::new(w, h, image.channels(), bytes(&mut values))?.into())
        }
        Value::Image(AnyImage::U16(image)) => {
            Ok(Image::new(w, h, image.channels(), words(&mut values))?.into())
        }
        other => Err(Error::internal(format!(
            "frames of {} aren't averaged",
            other.port_type()
        ))),
    }
}

/// Each of `value`'s samples, row by row, in order: a raw mosaic's sites, or an image's
/// samples, of bytes or words.
pub(crate) fn each(value: &Value, mut f: impl FnMut(u32)) -> Result<()> {
    match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => each_of(sites, f),
            Sites::U16(sites) => each_of(sites, f),
        },
        Value::Image(AnyImage::U8(image)) => each_of(image, &mut f),
        Value::Image(AnyImage::U16(image)) => each_of(image, &mut f),
        other => {
            return Err(Error::invalid_argument(format!(
                "the ISP takes raw mosaics and images of bytes or words, not {}",
                other.port_type()
            )));
        }
    }
    Ok(())
}

/// Each sample of `image`, row by row.
fn each_of<T: Sample + Copy + Into<u32>>(image: &Image<T>, mut f: impl FnMut(u32)) {
    for row in image.rows() {
        for v in row {
            f((*v).into());
        }
    }
}

/// The colour of each of a frame's samples, as numbers, and their names: a mosaic's sites by
/// the colour of their filter, its two greens one; an image's samples by their channel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Colours {
    /// Each sample's colour, in [`each`]'s order.
    pub(crate) of: Vec<u8>,
    /// Each colour's name.
    pub(crate) names: Vec<&'static str>,
    /// The frame's pixels across, and its samples a pixel.
    pub(crate) width: usize,
    /// Its pixels down.
    pub(crate) height: usize,
    /// Its samples a pixel: 1 for a mosaic.
    pub(crate) channels: usize,
    /// Whether it is a mosaic, its sites of each colour every other one.
    pub(crate) mosaic: bool,
}

impl Colours {
    /// The colours of `value`'s samples.
    pub(crate) fn of(value: &Value) -> Result<Colours> {
        let raster = value
            .raster()
            .ok_or_else(|| Error::internal("a raster's colours"))?;
        let (w, h) = (raster.width as usize, raster.height as usize);
        match value {
            Value::Raw(mosaic) => {
                let pattern = mosaic.pattern();
                let mut of = Vec::with_capacity(w * h);
                for y in 0..h as u32 {
                    for x in 0..w as u32 {
                        of.push(match pattern.channel_at(x, y) {
                            tetera_ext_api::core::frame::Channel::Red => 0,
                            tetera_ext_api::core::frame::Channel::Blue => 2,
                            _ => 1,
                        });
                    }
                }
                Ok(Colours {
                    of,
                    names: vec!["red", "green", "blue"],
                    width: w,
                    height: h,
                    channels: 1,
                    mosaic: true,
                })
            }
            Value::Image(_) => {
                let channels = raster.channels().count();
                let names = match channels {
                    1 => vec!["grey"],
                    3 => vec!["red", "green", "blue"],
                    _ => vec!["red", "green", "blue", "alpha"][..channels.min(4)].to_vec(),
                };
                let of = (0..w * h * channels)
                    .map(|k| (k % channels) as u8)
                    .collect();
                Ok(Colours {
                    of,
                    names,
                    width: w,
                    height: h,
                    channels,
                    mosaic: false,
                })
            }
            other => Err(Error::internal(format!(
                "no colours in {}",
                other.port_type()
            ))),
        }
    }

    /// Each colour's mean of `values`, one a sample, over the pixels `x0..x1` × `y0..y1`.
    pub(crate) fn means(
        &self,
        values: &[f64],
        (x0, x1): (usize, usize),
        (y0, y1): (usize, usize),
    ) -> Vec<f64> {
        let n = self.names.len();
        let (mut sum, mut count) = (vec![0.0f64; n], vec![0u64; n]);
        for y in y0..y1 {
            let row = y * self.width * self.channels;
            for k in row + x0 * self.channels..row + x1 * self.channels {
                let c = usize::from(self.of[k]);
                sum[c] += values[k];
                count[c] += 1;
            }
        }
        (0..n).map(|c| sum[c] / count[c].max(1) as f64).collect()
    }

    /// Each colour's mean of `values` over the whole frame.
    pub(crate) fn whole(&self, values: &[f64]) -> Vec<f64> {
        self.means(values, (0, self.width), (0, self.height))
    }
}

/// The `q`th quantile of `values`, by selection.
pub(crate) fn quantile(values: &mut [f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let k = ((values.len() - 1) as f64 * q).round() as usize;
    let (_, v, _) = values.select_nth_unstable_by(k, f64::total_cmp);
    *v
}

/// A frame's samples as numbers, in [`each`]'s order.
pub(crate) fn values(value: &Value) -> Result<Vec<f64>> {
    let mut out = Vec::new();
    each(value, |v| out.push(f64::from(v)))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::BayerPattern;

    fn mosaic(values: &[u16], w: u32, h: u32) -> Value {
        let sites = Image::new(w, h, Channels::One, values.to_vec()).unwrap();
        Value::Raw(Mosaic::new(BayerPattern::Grbg, 12, Sites::from(sites)).unwrap())
    }

    #[test]
    fn a_stacks_mean_rounds_halves_up_in_the_frames_own_kind() {
        let mut stack = Stack::new(mosaic(&[0, 1, 4095, 7], 2, 2)).unwrap();
        stack.add(&mosaic(&[1, 1, 4094, 8], 2, 2)).unwrap();
        assert_eq!(stack.frames(), 2);
        assert_eq!(stack.means(), [0.5, 1.0, 4094.5, 7.5]);
        assert_eq!(stack.mean().unwrap(), mosaic(&[1, 1, 4095, 8], 2, 2));
        let other = mosaic(&[0; 8], 4, 2);
        let refused = stack.add(&other).unwrap_err();
        assert!(
            refused.message().contains("changed their size"),
            "{refused}"
        );
    }

    #[test]
    fn a_mosaics_colours_follow_its_pattern_and_an_images_its_channels() {
        let colours = Colours::of(&mosaic(&[0; 4], 2, 2)).unwrap();
        // GRBG: green, red, then blue, green.
        assert_eq!(colours.of, [1, 0, 2, 1]);
        assert_eq!(colours.whole(&[2.0, 4.0, 6.0, 4.0]), [4.0, 3.0, 6.0]);
        let rgb: Value = Image::new(2, 1, Channels::Three, vec![1u8, 2, 3, 4, 5, 6])
            .unwrap()
            .into();
        let colours = Colours::of(&rgb).unwrap();
        assert_eq!(
            (colours.of.as_slice(), colours.names.len()),
            ([0, 1, 2, 0, 1, 2].as_slice(), 3)
        );
        assert_eq!(colours.whole(&values(&rgb).unwrap()), [2.5, 3.5, 4.5]);
    }
}
