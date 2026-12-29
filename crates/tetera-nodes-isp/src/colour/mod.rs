//! Colour (P3.07, ADR-0046): the workflows [`WHITE_BALANCE`], from an empty, lit view, and
//! [`COLOUR_MATRIX`], from a colour chart, kept as the current set's colour part; and the
//! nodes that apply them in the live view: [`BALANCE_NODE`] on a raw mosaic and
//! [`BALANCE_IMAGE_NODE`] on an RGB image, which gain each colour by the set's white balance,
//! and [`MATRIX_NODE`], after demosaicing, which takes each pixel through the set's colour
//! matrix.
//!
//! **In the preview** ([`preview`]), as a camera's ISP has them: for a Bayer mosaic, the
//! white balance after the dark and the flat, before the mosaic is binned and demosaiced,
//! and the colour matrix after demosaicing, before the frame is resized; for RGB, both after
//! the flat, in that order. A grey camera has neither.
//!
//! **Each part is on while it is in the current set:** taken out, its step passes its frames
//! through, and the other part stays on. A step gives its frame as it came where the set has
//! no such part, or the frame no colour to correct, as a grey image hasn't; and so does every
//! step until the ISP is attached. On a CUDA device, `tetera-compute`'s kernels do it, bit for
//! bit as on the host.

mod balance;
mod chart;
mod measure;

pub use balance::{WhiteBalanceReport, WhiteBalanceSettings, WhiteBalanceTaken};
pub use chart::{
    CHART, ChartPatch, ColourError, ColourMatrixReport, ColourMatrixSettings, ColourMatrixTaken,
};

use crate::step::{self, Correcting, Correction, Seam, pitch, view, written};
use crate::{Isp, Now};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
use tetera_acquire::Shape;
use tetera_compute::CudaBackend;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::node::node::{parameters, wrong_at};
use tetera_ext_api::node::{
    AnyImage, Backends, Channels, Descriptor, DeviceValue, Image, Mosaic, NoParameters, Node,
    PortSpec, PortType, Raster, RasterKind, Recipe, Sample, SampleType, Sites, Step, Value,
    Version as NodeVersion,
};
use tetera_imaging::Integer;
use tetera_imaging::colour::{self, Colours};
use tetera_store::calibration::{Calibrations, Version};

/// The white balance's workflow's ID, which names its Thing and its jobs' kind. P3.04's
/// camera calibration runs it by this ID, for a colour camera.
pub const WHITE_BALANCE: &str = "white_balance";

/// The colour matrix's workflow's ID.
pub const COLOUR_MATRIX: &str = "colour_matrix";

/// The node that gains each colour of a raw mosaic by the current set's white balance.
pub const BALANCE_NODE: &str = "tetera.isp.white_balance";

/// The node that gains each colour of an RGB image by the current set's white balance.
pub const BALANCE_IMAGE_NODE: &str = "tetera.isp.white_balance_image";

/// The node that takes each pixel of an RGB image through the current set's colour matrix.
pub const MATRIX_NODE: &str = "tetera.isp.colour_matrix";

/// What the white balance's nodes say they do.
const BALANCE_SUMMARY: &str = "Each colour gained by the current calibration set's white \
                               balance, rounded and clamped to full scale: the frame as it came \
                               where the set has none.";

/// What the colour matrix's node says it does.
const MATRIX_SUMMARY: &str = "Each pixel's red, green and blue made of all three by the current \
                              calibration set's colour matrix, rounded and clamped to full \
                              scale: the frame as it came where the set has none, or it is grey.";

/// What an image node's second output says.
const UNCORRECTED: &str = "It as it came. With two images, the node is no live view's choice: \
                           the preview's own recipe has it already, so a frame is never \
                           corrected twice.";

/// The parameters of `tetera.isp.white_balance_image` and `tetera.isp.colour_matrix`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColourImageParameters {
    /// The bits its samples carry, 1 to 16: a sample is clamped to the largest they hold.
    /// All its samples' bits when left out.
    #[serde(default)]
    #[schemars(range(min = 1, max = 16))]
    pub significant_bits: Option<u8>,
}

static BALANCE: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(BALANCE_NODE, NodeVersion::new(1, 0, 0), BALANCE_SUMMARY)
        .input(PortSpec::new(
            "raw",
            PortType::Raw,
            "The camera's mosaic, less its dark and with its flat divided out.",
        ))
        .output(PortSpec::new(
            "raw",
            PortType::Raw,
            "It white-balanced, in the same pattern and bits.",
        ))
        .parameters::<NoParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

static BALANCE_IMAGE: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        BALANCE_IMAGE_NODE,
        NodeVersion::new(1, 0, 0),
        BALANCE_SUMMARY,
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The camera's image, RGB of bytes or words, less its dark and with its flat \
             divided out. A grey one passes through.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "It white-balanced, of the same channels and samples.",
        )
        .following("image"),
    )
    .output(PortSpec::new("uncorrected", PortType::ANY_IMAGE, UNCORRECTED).following("image"))
    .parameters::<ColourImageParameters>()
    .backends(Backends::Both)
    .live()
    .stateful()
});

static MATRIX: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(MATRIX_NODE, NodeVersion::new(1, 0, 0), MATRIX_SUMMARY)
        .input(PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "The camera's image white-balanced, RGB of bytes or words, demosaiced where it \
             was a mosaic. A grey one passes through.",
        ))
        .output(
            PortSpec::new(
                "image",
                PortType::ANY_IMAGE,
                "It through the colour matrix, of the same channels and samples.",
            )
            .following("image"),
        )
        .output(PortSpec::new("uncorrected", PortType::ANY_IMAGE, UNCORRECTED).following("image"))
        .parameters::<ColourImageParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

/// Which of the colour's nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    /// `tetera.isp.white_balance`.
    Balance,
    /// `tetera.isp.white_balance_image`.
    BalanceImage,
    /// `tetera.isp.colour_matrix`.
    Matrix,
}

/// One of the colour's nodes, over the ISP's sets.
struct ColourNode {
    isp: Arc<Isp>,
    which: Which,
}

impl Node for ColourNode {
    fn descriptor(&self) -> &Descriptor {
        match self.which {
            Which::Balance => &BALANCE,
            Which::BalanceImage => &BALANCE_IMAGE,
            Which::Matrix => &MATRIX,
        }
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let isp = self.isp.clone();
        if self.which == Which::Balance {
            let NoParameters {} = parameters(params)?;
            let balance = Balance {
                significant_bits: None,
            };
            return Ok(Box::new(Correcting::new(BALANCE_NODE, isp, balance, false)));
        }
        let p: ColourImageParameters = parameters(params)?;
        if let Some(bits) = p.significant_bits
            && !(1..=16).contains(&bits)
        {
            return Err(wrong_at(
                "/significant_bits",
                format!("a sample carries 1 to 16 bits, not {bits}"),
            ));
        }
        let significant_bits = p.significant_bits;
        Ok(match self.which {
            Which::Matrix => {
                let matrix = Matrix { significant_bits };
                Box::new(Correcting::new(MATRIX_NODE, isp, matrix, true))
            }
            _ => {
                let balance = Balance { significant_bits };
                Box::new(Correcting::new(BALANCE_IMAGE_NODE, isp, balance, true))
            }
        })
    }
}

/// The largest value `bits` bits hold.
pub(crate) fn full(bits: u8) -> u32 {
    (1u32 << bits.clamp(1, 16)) - 1
}

/// The full scale of an image's samples, `bits` wide, as `significant_bits` says, where its
/// node is told.
fn image_max(significant_bits: Option<u8>, bits: u8) -> u32 {
    full(significant_bits.map_or(bits, |b| b.min(bits)))
}

/// Whether `raster` is an RGB image of bytes or words.
fn is_rgb(raster: Raster) -> bool {
    matches!(
        raster.kind,
        RasterKind::Image {
            channels: Channels::Three,
            sample: SampleType::U8 | SampleType::U16,
        }
    )
}

/// The white balance: the current set's gains, on a mosaic's sites by their colour, or on an
/// RGB image's samples by their channel.
pub(crate) struct Balance {
    /// The bits an image's samples carry, where its node is told; a mosaic carries its own.
    pub(crate) significant_bits: Option<u8>,
}

impl Correction for Balance {
    type Picked = [f64; 3];

    fn pick(&self, version: &Version, _now: &Now) -> Option<[f64; 3]> {
        version.white_balance.as_ref().map(|part| part.gains)
    }

    fn fits(&self, _gains: &[f64; 3], raster: Raster) -> bool {
        matches!(raster.kind, RasterKind::Raw { .. }) || is_rgb(raster)
    }

    fn prepare(&self, _sets: &Calibrations, _set: u32, gains: &[f64; 3]) -> Result<Value> {
        let fixed = colour::fixed_gains(*gains)?;
        Ok(Image::new(3, 1, Channels::One, fixed.to_vec())?.into())
    }

    fn cpu(&self, frame: &Value, gains: &Value) -> Result<Value> {
        let gains = fixed_gains(gains)?;
        match frame {
            Value::Raw(mosaic) => {
                let colours = Colours::Mosaic(mosaic.pattern());
                let max = full(mosaic.significant_bits());
                let sites = match mosaic.sites() {
                    Sites::U8(sites) => Sites::from(balanced(sites, colours, gains, max)?),
                    Sites::U16(sites) => Sites::from(balanced(sites, colours, gains, max)?),
                };
                Mosaic::new(mosaic.pattern(), mosaic.significant_bits(), sites).map(Value::Raw)
            }
            Value::Image(AnyImage::U8(image)) => {
                let max = image_max(self.significant_bits, 8);
                Ok(balanced(image, Colours::Rgb, gains, max)?.into())
            }
            Value::Image(AnyImage::U16(image)) => {
                let max = image_max(self.significant_bits, 16);
                Ok(balanced(image, Colours::Rgb, gains, max)?.into())
            }
            other => Err(Error::invalid_argument(format!(
                "a white balance takes mosaics and RGB images of bytes or words, not {}",
                other.port_type()
            ))),
        }
    }

    fn cuda(&self, gpu: &CudaBackend, frame: &DeviceValue, gains: &DeviceValue) -> Result<Value> {
        let raster = frame.raster();
        let max = match raster.kind {
            RasterKind::Raw {
                significant_bits, ..
            } => full(significant_bits),
            _ => image_max(self.significant_bits, raster.sample().bytes() as u8 * 8),
        };
        let kernels = gpu.isp();
        let pitch = pitch(raster);
        let out = match raster.sample() {
            SampleType::U8 => kernels
                .balance::<u8>(frame, gains, max)?
                .into_value(raster, pitch)?,
            SampleType::U16 => kernels
                .balance::<u16>(frame, gains, max)?
                .into_value(raster, pitch)?,
            other => {
                return Err(Error::internal(format!(
                    "{BALANCE_NODE} was given samples of {other} on a GPU"
                )));
            }
        };
        Ok(Value::Device(out))
    }
}

/// The gains a white balance prepared: three words.
fn fixed_gains(prepared: &Value) -> Result<[u16; 3]> {
    match prepared {
        Value::Image(AnyImage::U16(gains)) => match gains.samples() {
            [r, g, b, ..] => Ok([*r, *g, *b]),
            _ => Err(Error::internal("a white balance's gains are three")),
        },
        _ => Err(Error::internal("a white balance's gains are words")),
    }
}

/// `frame`, of `colours`, white-balanced by `gains`, clamped to `max`.
fn balanced<T: Sample + Integer>(
    frame: &Image<T>,
    colours: Colours,
    gains: [u16; 3],
    max: u32,
) -> Result<Image<T>> {
    let f = view(frame)?;
    let (w, h, channels) = (frame.width(), frame.height(), frame.channels());
    written(w, h, channels, |out| {
        colour::balance_into(f, colours, gains, max, out)
    })
}

/// The colour matrix: the current set's, on an RGB image's pixels.
pub(crate) struct Matrix {
    /// The bits the image's samples carry, where its node is told.
    pub(crate) significant_bits: Option<u8>,
}

impl Correction for Matrix {
    type Picked = [[f64; 3]; 3];

    fn pick(&self, version: &Version, _now: &Now) -> Option<[[f64; 3]; 3]> {
        version.colour_matrix.as_ref().map(|part| part.matrix)
    }

    fn fits(&self, _matrix: &[[f64; 3]; 3], raster: Raster) -> bool {
        is_rgb(raster)
    }

    /// The matrix in its fixed point, as floats, which hold its integers exactly: the
    /// kernel's way, as a value has no integers but bytes and words.
    fn prepare(&self, _sets: &Calibrations, _set: u32, matrix: &[[f64; 3]; 3]) -> Result<Value> {
        let fixed = colour::fixed_matrix(matrix)?;
        let floats: Vec<f32> = fixed.iter().map(|m| *m as f32).collect();
        Ok(Image::new(9, 1, Channels::One, floats)?.into())
    }

    fn cpu(&self, frame: &Value, matrix: &Value) -> Result<Value> {
        let matrix = fixed_matrix(matrix)?;
        match frame {
            Value::Image(AnyImage::U8(image)) => {
                let max = image_max(self.significant_bits, 8);
                Ok(through(image, &matrix, max)?.into())
            }
            Value::Image(AnyImage::U16(image)) => {
                let max = image_max(self.significant_bits, 16);
                Ok(through(image, &matrix, max)?.into())
            }
            other => Err(Error::invalid_argument(format!(
                "a colour matrix takes RGB images of bytes or words, not {}",
                other.port_type()
            ))),
        }
    }

    fn cuda(&self, gpu: &CudaBackend, frame: &DeviceValue, matrix: &DeviceValue) -> Result<Value> {
        let raster = frame.raster();
        let max = image_max(self.significant_bits, raster.sample().bytes() as u8 * 8);
        let kernels = gpu.isp();
        let pitch = pitch(raster);
        let out = match raster.sample() {
            SampleType::U8 => kernels
                .colour_matrix::<u8>(frame, matrix, max)?
                .into_value(raster, pitch)?,
            SampleType::U16 => kernels
                .colour_matrix::<u16>(frame, matrix, max)?
                .into_value(raster, pitch)?,
            other => {
                return Err(Error::internal(format!(
                    "{MATRIX_NODE} was given samples of {other} on a GPU"
                )));
            }
        };
        Ok(Value::Device(out))
    }
}

/// The matrix a colour matrix prepared: nine floats, each an integer.
fn fixed_matrix(prepared: &Value) -> Result<[i32; 9]> {
    let Value::Image(AnyImage::F32(floats)) = prepared else {
        return Err(Error::internal("a colour matrix is floats"));
    };
    let samples = floats.samples();
    if samples.len() < 9 {
        return Err(Error::internal("a colour matrix is nine entries"));
    }
    Ok(std::array::from_fn(|k| samples[k] as i32))
}

/// `frame`, RGB, through `matrix`, clamped to `max`.
fn through<T: Sample + Integer>(frame: &Image<T>, matrix: &[i32; 9], max: u32) -> Result<Image<T>> {
    let f = view(frame)?;
    let (w, h, channels) = (frame.width(), frame.height(), frame.channels());
    written(w, h, channels, |out| {
        colour::colour_matrix_into(f, matrix, max, out)
    })
}

/// Registers this module's nodes, [`BALANCE_NODE`], [`BALANCE_IMAGE_NODE`] and
/// [`MATRIX_NODE`], and its workflows, [`WHITE_BALANCE`] and [`COLOUR_MATRIX`], reading and
/// recording `isp`'s sets.
pub fn register(r: &mut Registrar, isp: &Arc<Isp>) -> Result<()> {
    for which in [Which::Balance, Which::BalanceImage, Which::Matrix] {
        let isp = isp.clone();
        r.node(Arc::new(ColourNode { isp, which }))?;
    }
    r.workflow(Arc::new(balance::BalanceWorkflow::new(isp.clone())?))?;
    r.workflow(Arc::new(chart::ChartWorkflow::new(isp.clone())?))
}

/// The seam after demosaicing: before the resize, at its image.
const AFTER_DEMOSAICING: Seam = Seam {
    before: "fit",
    input: "image",
    mosaic: false,
};

/// `recipe` with this module's steps, `white_balance` and `colour_matrix`, put in for
/// previews of `shape`, after the dark and the flat: for a Bayer mosaic, the white balance on
/// the mosaic, before it is binned, and the colour matrix after demosaicing, before the frame
/// is resized; for RGB, both before the resize, in turn. An image's steps are told the bits
/// its samples carry. A grey camera's recipe is as it came.
pub fn preview(_isp: &Isp, recipe: Recipe, shape: &Shape) -> Result<Recipe> {
    let Some(seam) = step::seam(shape.format) else {
        return Ok(recipe);
    };
    let bits = |bits: u8| {
        let mut parameters = serde_json::Map::new();
        parameters.insert("significant_bits".to_owned(), bits.into());
        parameters
    };
    Ok(match shape.format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Bayer16 { .. } => {
            let significant_bits = match shape.format {
                PixelFormat::Bayer16 {
                    significant_bits, ..
                } => significant_bits,
                _ => 8,
            };
            let no = serde_json::Map::new();
            let recipe = step::put_in(recipe, seam, "white_balance", BALANCE_NODE, no);
            let matrix = bits(significant_bits);
            step::put_in(
                recipe,
                AFTER_DEMOSAICING,
                "colour_matrix",
                MATRIX_NODE,
                matrix,
            )
        }
        PixelFormat::Rgb8 | PixelFormat::Rgb16 => {
            let significant_bits = match shape.format {
                PixelFormat::Rgb16 => 16,
                _ => 8,
            };
            let balance = bits(significant_bits);
            let recipe = step::put_in(recipe, seam, "white_balance", BALANCE_IMAGE_NODE, balance);
            let matrix = bits(significant_bits);
            step::put_in(recipe, seam, "colour_matrix", MATRIX_NODE, matrix)
        }
        _ => recipe,
    })
}

#[cfg(test)]
mod tests;
