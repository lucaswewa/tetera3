//! Denoising (P3.07, ADR-0046): the nodes [`TEMPORAL_NODE`], the mean of the last frames, and
//! [`BILATERAL_NODE`], the bilateral filter, each one the live view can run, chosen as its
//! node is, with its parameters (P2.24, ADR-0034): so neither runs unless chosen, and the
//! ISP has no setting of its own for them. Each takes an image, grey or RGB, of bytes or
//! words, as the live view has it after its resize, and gives one. On a CUDA device,
//! `tetera-compute`'s kernels do it, bit for bit as on the host.
//!
//! **The temporal mean starts again** whenever what it averages would change: the stage
//! starting or ending a move, or seen at a new place ([`Isp::stage`]); the camera set
//! otherwise ([`Isp::now`]); and a frame of another size or kind. While the stage is seen
//! moving, each frame passes through as it came. A step isn't told when its frame was
//! exposed, though: the frames in flight as a move ends, exposed before but run after, go
//! into the window, and the view shows them faintly until the window has passed them.
//!
//! **The bilateral filter's range σ** is a share of the image's full scale: that of the bits
//! its node is told its samples carry; else the camera's, while the ISP is attached to it,
//! as the live view's image is in the camera's own scale; else all its samples' bits.

use crate::step::{given, pitch, view};
use crate::{Isp, Now, StageSeen};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
use tetera_compute::CudaBackend;
use tetera_compute::kernels::isp::{BilateralTables, DeviceTemporal};
use tetera_compute::kernels::stock::Word;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::node::node::{parameters, wrong_at};
use tetera_ext_api::node::{
    AnyImage, Backends, Context, Descriptor, DeviceValue, Image, Node, PortSpec, PortType, Sample,
    SampleType, Step, Value, Version as NodeVersion,
};
use tetera_imaging::Integer;
use tetera_imaging::denoise::{self, Bilateral, MAX_WINDOW, MOST_SIGMA_SPATIAL, TemporalMean};

/// The node that gives the mean of the last frames.
pub const TEMPORAL_NODE: &str = "tetera.isp.temporal_mean";

/// The node that takes each frame through the bilateral filter.
pub const BILATERAL_NODE: &str = "tetera.isp.bilateral";

/// The frames the temporal mean averages, unless its parameters say otherwise.
pub const WINDOW: u32 = 4;

/// The bilateral filter's spatial σ, pixels, unless its parameters say otherwise.
pub const SIGMA_SPATIAL: f64 = 1.0;

/// The bilateral filter's range σ, a share of full scale, unless its parameters say
/// otherwise.
pub const SIGMA_RANGE: f64 = 0.02;

/// `tetera.isp.temporal_mean`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TemporalParameters {
    /// The frames averaged, 1 to 64: [`WINDOW`] when left out.
    #[serde(default = "window")]
    #[schemars(range(min = 1, max = 64))]
    pub window: u32,
}

/// [`WINDOW`], for serde.
fn window() -> u32 {
    WINDOW
}

/// `tetera.isp.bilateral`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BilateralParameters {
    /// The spatial σ, pixels, above 0 and at most 3.5: the filter reaches 2σ either way of a
    /// pixel. [`SIGMA_SPATIAL`] when left out.
    #[serde(default = "sigma_spatial")]
    #[schemars(range(min = 0.0, max = 3.5))]
    pub sigma_spatial: f64,
    /// The range σ, a share of the image's full scale, above 0 and at most 1: a difference
    /// well past it is an edge, and kept. [`SIGMA_RANGE`] when left out.
    #[serde(default = "sigma_range")]
    #[schemars(range(min = 0.0, max = 1.0))]
    pub sigma_range: f64,
    /// The bits its samples carry, 1 to 16, for its full scale: the camera's while the ISP
    /// is attached to it, else all its samples' bits, when left out.
    #[serde(default)]
    #[schemars(range(min = 1, max = 16))]
    pub significant_bits: Option<u8>,
}

/// [`SIGMA_SPATIAL`], for serde.
fn sigma_spatial() -> f64 {
    SIGMA_SPATIAL
}

/// [`SIGMA_RANGE`], for serde.
fn sigma_range() -> f64 {
    SIGMA_RANGE
}

static TEMPORAL: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        TEMPORAL_NODE,
        NodeVersion::new(1, 0, 0),
        "The exact mean of the last frames, rounded: started again as the stage moves or the \
         camera is set otherwise, and each frame as it came while the stage moves.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The frame, grey or RGB, of bytes or words.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "The mean of it and the frames before it, of the same channels and samples.",
        )
        .following("image"),
    )
    .parameters::<TemporalParameters>()
    .backends(Backends::Both)
    .live()
    .stateful()
});

static BILATERAL: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        BILATERAL_NODE,
        NodeVersion::new(1, 0, 0),
        "The bilateral filter: the noise smoothed, and the edges well above its range σ kept.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The frame, grey or RGB, of bytes or words, larger than the filter's reach each way.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "It filtered, of the same channels and samples.",
        )
        .following("image"),
    )
    .parameters::<BilateralParameters>()
    .backends(Backends::Both)
    .live()
    .stateful()
});

/// `tetera.isp.temporal_mean`, following the ISP's camera and stage.
struct TemporalNode {
    isp: Arc<Isp>,
}

impl Node for TemporalNode {
    fn descriptor(&self) -> &Descriptor {
        &TEMPORAL
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: TemporalParameters = parameters(params)?;
        if !(1..=MAX_WINDOW).contains(&p.window) {
            return Err(wrong_at(
                "/window",
                format!(
                    "a temporal mean averages 1 to {MAX_WINDOW} frames, not {}",
                    p.window
                ),
            ));
        }
        Ok(Box::new(Temporal {
            isp: self.isp.clone(),
            window: p.window,
            seen: None,
            windows: Windows::default(),
        }))
    }
}

/// What the temporal mean's window was averaging under: the camera as it was set, and the
/// stage as it was seen.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    now: Option<Arc<Now>>,
    stage: StageSeen,
}

/// The temporal mean's windows: of bytes or words, on the host or on a CUDA device. One at
/// most holds frames at a time.
#[derive(Default)]
struct Windows {
    host_u8: Option<TemporalMean<u8>>,
    host_u16: Option<TemporalMean<u16>>,
    device_u8: Option<DeviceTemporal<u8>>,
    device_u16: Option<DeviceTemporal<u16>>,
}

/// A sample the temporal mean averages, and its windows.
trait Windowed: Sample + Integer + Word {
    /// Its window on the host.
    fn host(windows: &mut Windows) -> &mut Option<TemporalMean<Self>>;
    /// Its window on a CUDA device.
    fn device(windows: &mut Windows) -> &mut Option<DeviceTemporal<Self>>;
}

impl Windowed for u8 {
    fn host(windows: &mut Windows) -> &mut Option<TemporalMean<u8>> {
        &mut windows.host_u8
    }

    fn device(windows: &mut Windows) -> &mut Option<DeviceTemporal<u8>> {
        &mut windows.device_u8
    }
}

impl Windowed for u16 {
    fn host(windows: &mut Windows) -> &mut Option<TemporalMean<u16>> {
        &mut windows.host_u16
    }

    fn device(windows: &mut Windows) -> &mut Option<DeviceTemporal<u16>> {
        &mut windows.device_u16
    }
}

/// The temporal mean's step.
struct Temporal {
    isp: Arc<Isp>,
    window: u32,
    seen: Option<Seen>,
    windows: Windows,
}

impl Temporal {
    /// `frame`, an image on the host, into its window, and the window's mean.
    fn on_host(&mut self, frame: &Value) -> Result<Value> {
        match frame {
            Value::Image(AnyImage::U8(image)) => pushed(&mut self.windows, self.window, image),
            Value::Image(AnyImage::U16(image)) => pushed(&mut self.windows, self.window, image),
            other => Err(Error::invalid_argument(format!(
                "a temporal mean takes images of bytes or words, not {}",
                other.port_type()
            ))),
        }
    }

    /// `frame`, an image on `gpu`, into its window there, and the window's mean.
    fn on_cuda(&mut self, gpu: &CudaBackend, frame: &DeviceValue) -> Result<Value> {
        match frame.raster().sample() {
            SampleType::U8 => pushed_on::<u8>(&mut self.windows, self.window, gpu, frame),
            SampleType::U16 => pushed_on::<u16>(&mut self.windows, self.window, gpu, frame),
            other => Err(Error::internal(format!(
                "{TEMPORAL_NODE} was given samples of {other} on a GPU"
            ))),
        }
    }
}

/// `image` into its window, of `window` frames, made where there is none, and the window's
/// mean.
fn pushed<T: Windowed>(windows: &mut Windows, window: u32, image: &Image<T>) -> Result<Value>
where
    AnyImage: From<Image<T>>,
{
    let slot = T::host(windows);
    if slot.is_none() {
        *slot = Some(TemporalMean::new(window)?);
    }
    let mean = slot.as_mut().expect("made just now").push(view(image)?)?;
    let (w, h) = (mean.width(), mean.height());
    Ok(Image::new(w, h, image.channels(), mean.into_samples())?.into())
}

/// `frame` into its window on `gpu`, of `window` frames, made again where there is none
/// there of its size and channels, and the window's mean there.
fn pushed_on<T: Windowed>(
    windows: &mut Windows,
    window: u32,
    gpu: &CudaBackend,
    frame: &DeviceValue,
) -> Result<Value> {
    let raster = frame.raster();
    let shape = (
        raster.width,
        raster.height,
        raster.channels().count() as u32,
    );
    let slot = T::device(windows);
    let fits = (slot.as_ref()).is_some_and(|d| d.shape() == shape && d.device() == gpu.name());
    if !fits {
        *slot = Some(DeviceTemporal::new(gpu, window, shape)?);
    }
    let window = slot.as_mut().expect("made just now");
    let mean = window.push(gpu.isp(), frame)?;
    Ok(Value::Device(mean.into_value(raster, pitch(raster))?))
}

impl Step for Temporal {
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [frame] = inputs else {
            return Err(given(TEMPORAL_NODE, inputs));
        };
        let seen = Seen {
            now: self.isp.now(),
            stage: self.isp.stage(),
        };
        if self.seen.as_ref() != Some(&seen) {
            self.windows = Windows::default();
            self.seen = Some(seen.clone());
        }
        if !seen.stage.still {
            self.windows = Windows::default();
            return Ok(vec![(*frame).clone()]);
        }
        let out = match (context.gpu(), frame) {
            (Some(gpu), Value::Device(on_gpu)) => match CudaBackend::from_gpu(gpu) {
                Some(cuda) => {
                    (self.windows.host_u8, self.windows.host_u16) = (None, None);
                    self.on_cuda(cuda, on_gpu)?
                }
                None => {
                    // Another GPU: through the host, and back.
                    let host = gpu.download(on_gpu)?;
                    Value::Device(gpu.upload(&self.on_host(&host)?)?)
                }
            },
            _ => {
                (self.windows.device_u8, self.windows.device_u16) = (None, None);
                self.on_host(frame)?
            }
        };
        Ok(vec![out])
    }
}

/// `tetera.isp.bilateral`, reading the ISP's camera for its full scale.
struct BilateralNode {
    isp: Arc<Isp>,
}

impl Node for BilateralNode {
    fn descriptor(&self) -> &Descriptor {
        &BILATERAL
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: BilateralParameters = parameters(params)?;
        if !(p.sigma_spatial > 0.0 && p.sigma_spatial <= MOST_SIGMA_SPATIAL) {
            return Err(wrong_at(
                "/sigma_spatial",
                format!(
                    "a spatial σ is above 0 and at most {MOST_SIGMA_SPATIAL} pixels, not {}",
                    p.sigma_spatial
                ),
            ));
        }
        if !(p.sigma_range > 0.0 && p.sigma_range <= 1.0) {
            return Err(wrong_at(
                "/sigma_range",
                format!(
                    "a range σ is above 0 and at most 1, a share of full scale, not {}",
                    p.sigma_range
                ),
            ));
        }
        if let Some(bits) = p.significant_bits
            && !(1..=16).contains(&bits)
        {
            return Err(wrong_at(
                "/significant_bits",
                format!("a sample carries 1 to 16 bits, not {bits}"),
            ));
        }
        Ok(Box::new(Filtering {
            isp: self.isp.clone(),
            parameters: p,
            filter: None,
            tables: None,
        }))
    }
}

/// The bilateral filter's step: its filter, for the full scale it was last made for, and its
/// tables on the CUDA device it last ran on.
struct Filtering {
    isp: Arc<Isp>,
    parameters: BilateralParameters,
    filter: Option<(u32, Bilateral)>,
    tables: Option<(String, u32, BilateralTables)>,
}

/// The bits the frames of a camera of `format` carry, as the live view's image has them.
fn bits_of(format: PixelFormat) -> Option<u8> {
    match format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Mono8 | PixelFormat::Rgb8 => Some(8),
        PixelFormat::Bayer16 {
            significant_bits, ..
        }
        | PixelFormat::Mono16 { significant_bits } => Some(significant_bits),
        PixelFormat::Rgb16 => Some(16),
        _ => None,
    }
}

impl Filtering {
    /// The full scale of an image of samples `bits` wide: of its node's bits, else the
    /// camera's, else its samples' own.
    fn full(&self, bits: u8) -> u32 {
        let camera = || self.isp.now().and_then(|now| bits_of(now.setup.format));
        let carried = self.parameters.significant_bits.or_else(camera);
        crate::colour::full(carried.map_or(bits, |b| b.min(bits)))
    }

    /// The filter for an image of samples `bits` wide, made again where its full scale
    /// changed.
    fn filter(&mut self, bits: u8) -> Result<&Bilateral> {
        let full = self.full(bits);
        if self.filter.as_ref().is_none_or(|(made, _)| *made != full) {
            let p = &self.parameters;
            let range = p.sigma_range * f64::from(full);
            self.filter = Some((full, Bilateral::new(p.sigma_spatial, range)?));
            self.tables = None;
        }
        Ok(&self.filter.as_ref().expect("made just now").1)
    }

    /// `frame`, an image on the host, filtered.
    fn on_host(&mut self, frame: &Value) -> Result<Value> {
        match frame {
            Value::Image(AnyImage::U8(image)) => filtered(self.filter(8)?, image),
            Value::Image(AnyImage::U16(image)) => filtered(self.filter(16)?, image),
            other => Err(Error::invalid_argument(format!(
                "the bilateral filter takes images of bytes or words, not {}",
                other.port_type()
            ))),
        }
    }

    /// `frame`, an image on `gpu`, filtered there, its tables copied there once.
    fn on_cuda(&mut self, gpu: &CudaBackend, frame: &DeviceValue) -> Result<Value> {
        let raster = frame.raster();
        let bits = raster.sample().bytes() as u8 * 8;
        let full = self.full(bits);
        self.filter(bits)?;
        let kernels = gpu.isp();
        let current =
            (self.tables.as_ref()).is_some_and(|(on, f, _)| on == gpu.name() && *f == full);
        if !current {
            let (_, filter) = self.filter.as_ref().expect("made just now");
            let (radius, spatial, range) = (filter.radius(), filter.spatial(), filter.range());
            let tables = kernels.upload_bilateral(radius, spatial, range)?;
            self.tables = Some((gpu.name().to_owned(), full, tables));
        }
        let (_, _, tables) = self.tables.as_ref().expect("copied just now");
        let pitch = pitch(raster);
        let out = match raster.sample() {
            SampleType::U8 => kernels
                .bilateral::<u8>(frame, tables)?
                .into_value(raster, pitch)?,
            SampleType::U16 => kernels
                .bilateral::<u16>(frame, tables)?
                .into_value(raster, pitch)?,
            other => {
                return Err(Error::internal(format!(
                    "{BILATERAL_NODE} was given samples of {other} on a GPU"
                )));
            }
        };
        Ok(Value::Device(out))
    }
}

/// `image` through `filter`.
fn filtered<T: Sample + Integer>(filter: &Bilateral, image: &Image<T>) -> Result<Value>
where
    AnyImage: From<Image<T>>,
{
    let out = denoise::bilateral(view(image)?, filter)?;
    let (w, h) = (out.width(), out.height());
    Ok(Image::new(w, h, image.channels(), out.into_samples())?.into())
}

impl Step for Filtering {
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [frame] = inputs else {
            return Err(given(BILATERAL_NODE, inputs));
        };
        let out = match (context.gpu(), frame) {
            (Some(gpu), Value::Device(on_gpu)) => match CudaBackend::from_gpu(gpu) {
                Some(cuda) => self.on_cuda(cuda, on_gpu)?,
                None => {
                    // Another GPU: through the host, and back.
                    let host = gpu.download(on_gpu)?;
                    Value::Device(gpu.upload(&self.on_host(&host)?)?)
                }
            },
            _ => self.on_host(frame)?,
        };
        Ok(vec![out])
    }
}

/// Registers this module's nodes, [`TEMPORAL_NODE`] and [`BILATERAL_NODE`], following
/// `isp`'s camera and stage.
pub fn register(r: &mut Registrar, isp: &Arc<Isp>) -> Result<()> {
    r.node(Arc::new(TemporalNode { isp: isp.clone() }))?;
    r.node(Arc::new(BilateralNode { isp: isp.clone() }))
}

#[cfg(test)]
mod tests;
