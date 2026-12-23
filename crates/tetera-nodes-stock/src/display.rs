//! `tetera.display`: the display transform, an image's levels and a tone curve, to the 8 bits
//! a person sees, by a table for each channel: `tetera-imaging`'s `DisplayTransform`, looked
//! up on the CPU, or by its kernel on the GPU.

use crate::step::{Both, Twins, given, no_floats, view, written};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::LazyLock;
use tetera_compute::CudaBackend;
use tetera_compute::kernels::stock::{DisplayTables, Rows, Word};
use tetera_ext_api::core::{Error, Result};
use tetera_imaging::{Curve, DisplayTransform, Integer, Levels};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Backends, Descriptor, DeviceValue, Image, Node, PortSpec, PortType, Raster,
    RasterKind, Sample, SampleType, Step, Value, Version,
};

/// `tetera.display`: an image's levels and a tone curve, to 8 bits.
#[derive(Debug, Clone, Copy)]
pub struct DisplayNode;

/// A channel's black and white levels: at or below `black` it shows black, at or above
/// `white` white.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LevelsParameter {
    /// The darkest value shown as black.
    pub black: u16,
    /// The brightest value shown as white, above `black`.
    pub white: u16,
}

/// A tone curve, from black to white: `"linear"`, `"srgb"`, or `{"gamma": 2.2}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CurveParameter {
    /// As it is.
    Linear,
    /// The sRGB transfer function: linear near black, then a power of 1/2.4.
    #[default]
    Srgb,
    /// `t^(1/γ)`, for a γ above 0.
    Gamma(f64),
}

impl From<CurveParameter> for Curve {
    fn from(curve: CurveParameter) -> Self {
        match curve {
            CurveParameter::Linear => Curve::Linear,
            CurveParameter::Srgb => Curve::Srgb,
            CurveParameter::Gamma(gamma) => Curve::Gamma(gamma),
        }
    }
}

/// `tetera.display`'s parameters.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisplayParameters {
    /// Each channel's levels, in order; or one, for every channel. A 12-bit camera's whole
    /// range is `[{"black": 0, "white": 4095}]`.
    #[schemars(length(min = 1, max = 4))]
    pub levels: Vec<LevelsParameter>,
    /// The tone curve: sRGB's when left out.
    #[serde(default)]
    pub curve: CurveParameter,
}

static DISPLAY: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.display",
        Version::new(1, 0, 0),
        "An image's levels and a tone curve, to 8 bits, by a table for each channel.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The image, of u8 or u16.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::Image {
                channels: None,
                sample: Some(SampleType::U8),
            },
            "It for display, in bytes, its channels kept.",
        )
        .following("image"),
    )
    .parameters::<DisplayParameters>()
    .backends(Backends::Both)
    .live()
});

impl Node for DisplayNode {
    fn descriptor(&self) -> &Descriptor {
        &DISPLAY
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: DisplayParameters = parameters(params)?;
        if p.levels.is_empty() || p.levels.len() > 4 {
            return Err(wrong_at(
                "/levels",
                format!("levels are for 1 to 4 channels, not {}", p.levels.len()),
            ));
        }
        for (i, level) in p.levels.iter().enumerate() {
            if level.white <= level.black {
                return Err(wrong_at(
                    format!("/levels/{i}/white"),
                    format!(
                        "white, {}, must be above black, {}",
                        level.white, level.black
                    ),
                ));
            }
        }
        if let CurveParameter::Gamma(gamma) = p.curve
            && !(gamma.is_finite() && gamma > 0.0)
        {
            return Err(wrong_at(
                "/curve/gamma",
                format!("a gamma must be above 0, not {gamma}"),
            ));
        }
        let levels = (p.levels.iter())
            .map(|l| Levels {
                black: l.black,
                white: l.white,
            })
            .collect();
        // The tables are made at the first run, for the image's channels.
        Ok(Box::new(Both(DisplayStep {
            levels,
            curve: p.curve.into(),
            transform: None,
            tables: None,
        })))
    }
}

/// The display transform for the channels that come in, and its tables on the GPU, both
/// made at the first run and kept while that many channels keep coming.
struct DisplayStep {
    levels: Vec<Levels>,
    curve: Curve,
    transform: Option<DisplayTransform>,
    tables: Option<DisplayTables>,
}

impl DisplayStep {
    /// The transform for an image of `channels`, made now if they have changed.
    fn transform(&mut self, channels: u8) -> Result<&DisplayTransform> {
        let n = self.levels.len();
        if n != 1 && n != usize::from(channels) {
            return Err(Error::invalid_argument(format!(
                "the display transform has levels for {n} channels, and the image has {channels}"
            )));
        }
        if self
            .transform
            .as_ref()
            .is_none_or(|t| t.channels() != channels)
        {
            let transform = match n {
                1 => DisplayTransform::uniform(channels, self.levels[0], self.curve)?,
                _ => DisplayTransform::new(&self.levels, self.curve)?,
            };
            self.transform = Some(transform);
            self.tables = None;
        }
        Ok(self.transform.as_ref().expect("made above"))
    }

    /// `image` through the transform, on the host.
    fn host<T: Sample + Integer>(&mut self, image: &Image<T>) -> Result<Image<u8>> {
        let transform = self.transform(image.channels().into())?;
        let input = view(image)?;
        written(image.width(), image.height(), image.channels(), |out| {
            tetera_imaging::display_into(input, transform, out)
        })
    }

    /// The image `on_gpu`, of `T`s, through the transform on `gpu`.
    fn device<T: Word>(&mut self, gpu: &CudaBackend, on_gpu: &DeviceValue) -> Result<Value> {
        let raster = on_gpu.raster();
        let channels = raster.channels();
        self.transform(channels.into())?;
        if self.tables.is_none() {
            let transform = self.transform.as_ref().expect("made above");
            let tables = DisplayTables::upload(gpu, channels.count() as u32, transform.tables())?;
            self.tables = Some(tables);
        }
        let tables = self.tables.as_ref().expect("made above");
        let out = gpu.stock().display(Rows::<T>::of(on_gpu)?, tables)?;
        let raster = Raster {
            kind: RasterKind::Image {
                channels,
                sample: SampleType::U8,
            },
            ..raster
        };
        Ok(Value::Device(out.into_value(raster, raster.row_bytes())?))
    }
}

impl Twins for DisplayStep {
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(image)] = inputs else {
            return Err(given("tetera.display", inputs));
        };
        Ok(vec![match image {
            AnyImage::U8(i) => self.host(i)?.into(),
            AnyImage::U16(i) => self.host(i)?.into(),
            _ => return Err(no_floats("tetera.display")),
        }])
    }

    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Device(on_gpu)] = inputs else {
            return Err(given("tetera.display", inputs));
        };
        let RasterKind::Image { sample, .. } = on_gpu.raster().kind else {
            return Err(given("tetera.display", inputs));
        };
        Ok(vec![match sample {
            SampleType::U8 => self.device::<u8>(gpu, on_gpu)?,
            SampleType::U16 => self.device::<u16>(gpu, on_gpu)?,
            _ => return Err(no_floats("tetera.display")),
        }])
    }
}
