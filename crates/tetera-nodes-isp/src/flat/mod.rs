//! A master flat (P3.06): the workflow [`ID`], frames of an empty, lit view at three places on
//! the slide, combined (P3.14); and the nodes [`NODE`], on a raw mosaic, and [`IMAGE_NODE`], on
//! grey and RGB, which divide the current set's out of each frame.
//!
//! A node takes the set's master flat less the flat's own dark, the set's dark of the flat's
//! exposure and gain, and makes its gains once, on the host: each site's colour's mean over
//! its own value, in 1/4096ths, for the four sites of a mosaic's tile, or each channel of an
//! image (`tetera-imaging`'s `correct`). Each frame is multiplied by them, rounded and
//! clamped to its full scale: the vignetting and the dust on the optics go. A flat whose dark
//! isn't taken yet applies to nothing, and its frames pass through, until a run of `dark`
//! takes it. On a CUDA device, `tetera-compute`'s kernel multiplies, bit for bit as on the
//! host.
//!
//! The flat goes after the dark in the preview's recipe, so a frame reaching it is less its
//! own dark already.

mod workflow;

pub use workflow::{FlatReport, FlatSettings, FlatTaken, Uniformity};

use crate::Isp;
use crate::step::{self, Correcting, Correction, pitch, view, written};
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
use tetera_imaging::correct;
use tetera_imaging::{Integer, MosaicLayout, MosaicRef};
use tetera_store::calibration::{Calibrations, Master, Version};

/// The workflow's ID, which names its Thing and its jobs' kind. P3.04's camera calibration
/// runs it by this ID.
pub const ID: &str = "flat";

/// The node that divides a master flat out of a raw mosaic.
pub const NODE: &str = "tetera.isp.flat";

/// The node that divides a master flat out of an image, grey or RGB.
pub const IMAGE_NODE: &str = "tetera.isp.flat_image";

/// What the nodes say they do.
const SUMMARY: &str = "The current calibration set's master flat divided out, as gains rounded \
                       and clamped to full scale: the frame as it came where the set has none, \
                       or its flat no dark yet.";

/// `tetera.isp.flat_image`'s parameters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlatImageParameters {
    /// The bits its samples carry, 1 to 16: a sample is clamped to the largest they hold.
    /// All its samples' bits when left out.
    #[serde(default)]
    #[schemars(range(min = 1, max = 16))]
    pub significant_bits: Option<u8>,
}

static FLAT: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(NODE, NodeVersion::new(1, 0, 0), SUMMARY)
        .input(PortSpec::new(
            "raw",
            PortType::Raw,
            "The camera's mosaic, less its dark.",
        ))
        .output(PortSpec::new(
            "raw",
            PortType::Raw,
            "It with the flat divided out, in the same pattern and bits.",
        ))
        .parameters::<NoParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

static FLAT_IMAGE: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(IMAGE_NODE, NodeVersion::new(1, 0, 0), SUMMARY)
        .input(PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "The camera's image, grey or RGB, of bytes or words, less its dark.",
        ))
        .output(
            PortSpec::new(
                "image",
                PortType::ANY_IMAGE,
                "It with the flat divided out, of the same channels and samples.",
            )
            .following("image"),
        )
        .output(
            PortSpec::new(
                "uncorrected",
                PortType::ANY_IMAGE,
                "It as it came. With two images, the node is no live view's choice: the \
                 preview's own recipe has it already, so a frame is never corrected twice.",
            )
            .following("image"),
        )
        .parameters::<FlatImageParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

/// `tetera.isp.flat` or `tetera.isp.flat_image`, over the ISP's sets.
struct FlatNode {
    isp: Arc<Isp>,
    image: bool,
}

impl Node for FlatNode {
    fn descriptor(&self) -> &Descriptor {
        match self.image {
            true => &FLAT_IMAGE,
            false => &FLAT,
        }
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let (node, significant_bits) = match self.image {
            true => {
                let p: FlatImageParameters = parameters(params)?;
                if let Some(bits) = p.significant_bits
                    && !(1..=16).contains(&bits)
                {
                    return Err(wrong_at(
                        "/significant_bits",
                        format!("a sample carries 1 to 16 bits, not {bits}"),
                    ));
                }
                (IMAGE_NODE, p.significant_bits)
            }
            false => {
                let NoParameters {} = parameters(params)?;
                (NODE, None)
            }
        };
        let flat = Flat { significant_bits };
        let step = Correcting::new(node, self.isp.clone(), flat, self.image);
        Ok(Box::new(step))
    }
}

/// The largest value `bits` bits hold.
fn full(bits: u8) -> u32 {
    (1u32 << bits.clamp(1, 16)) - 1
}

/// The flat field: the current set's master flat, less its own dark, as gains.
pub(crate) struct Flat {
    /// The bits an image's samples carry, where its node is told; a mosaic carries its own.
    significant_bits: Option<u8>,
}

impl Flat {
    /// The full scale of an image of samples `bits` wide.
    fn max(&self, bits: u8) -> u32 {
        full(self.significant_bits.map_or(bits, |b| b.min(bits)))
    }
}

impl Correction for Flat {
    type Picked = Vec<Master>;

    fn pick(&self, version: &Version, _now: &crate::Now) -> Option<Vec<Master>> {
        let flat = version.flat.as_ref()?;
        Some(vec![flat.master, flat.dark?])
    }

    fn fits(&self, picked: &Vec<Master>, raster: Raster) -> bool {
        step::of_raster(picked, raster)
    }

    fn prepare(&self, sets: &Calibrations, set: u32, picked: &Vec<Master>) -> Result<Value> {
        let [flat, dark] = picked.as_slice() else {
            return Err(Error::internal("a flat is its master and its dark"));
        };
        let flat = sets.master(set, flat)?;
        let dark = sets.master(set, dark)?;
        gains(&crate::dark::subtracted(&flat, &dark)?)
    }

    fn cpu(&self, frame: &Value, gains: &Value) -> Result<Value> {
        let Value::Image(AnyImage::U16(gains)) = gains else {
            return Err(Error::internal("a flat's gains are words"));
        };
        match frame {
            Value::Raw(mosaic) => {
                let max = full(mosaic.significant_bits());
                let sites = match mosaic.sites() {
                    Sites::U8(sites) => Sites::from(times(sites, gains, max)?),
                    Sites::U16(sites) => Sites::from(times(sites, gains, max)?),
                };
                Mosaic::new(mosaic.pattern(), mosaic.significant_bits(), sites).map(Value::Raw)
            }
            Value::Image(AnyImage::U8(image)) => Ok(times(image, gains, self.max(8))?.into()),
            Value::Image(AnyImage::U16(image)) => Ok(times(image, gains, self.max(16))?.into()),
            other => Err(Error::invalid_argument(format!(
                "a flat field divides out of mosaics and images of bytes or words, not {}",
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
            _ => self.max(raster.sample().bytes() as u8 * 8),
        };
        let kernels = gpu.correct();
        let pitch = pitch(raster);
        let out = match raster.sample() {
            SampleType::U8 => kernels
                .flatten::<u8>(frame, gains, max)?
                .into_value(raster, pitch)?,
            SampleType::U16 => kernels
                .flatten::<u16>(frame, gains, max)?
                .into_value(raster, pitch)?,
            other => {
                return Err(Error::internal(format!(
                    "{NODE} was given samples of {other} on a GPU"
                )));
            }
        };
        Ok(Value::Device(out))
    }
}

/// `frame` times `gains`, rounded and clamped to `max`.
fn times<T: Sample + Integer>(frame: &Image<T>, gains: &Image<u16>, max: u32) -> Result<Image<T>> {
    let (f, g) = (view(frame)?, view(gains)?);
    let (w, h, channels) = (frame.width(), frame.height(), frame.channels());
    written(w, h, channels, |out| correct::flatten_into(f, g, max, out))
}

/// The gains of `less`, a master flat less its dark: a mosaic's by its four sites, an image's
/// by its channels, as an image of words of its size.
pub(crate) fn gains(less: &Value) -> Result<Value> {
    let made = match less {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => correct::mosaic_gains(mosaic_view(mosaic, sites)?)?,
            Sites::U16(sites) => correct::mosaic_gains(mosaic_view(mosaic, sites)?)?,
        },
        Value::Image(AnyImage::U8(image)) => correct::image_gains(view(image)?)?,
        Value::Image(AnyImage::U16(image)) => correct::image_gains(view(image)?)?,
        other => {
            return Err(Error::invalid_argument(format!(
                "a flat field is made of a mosaic or an image of bytes or words, not {}",
                other.port_type()
            )));
        }
    };
    let channels = Channels::try_from(made.channels()).map_err(Error::internal)?;
    let (w, h) = (made.width(), made.height());
    Ok(Image::new(w, h, channels, made.into_samples())?.into())
}

/// The sites `sites` of `mosaic`, as `tetera-imaging` reads them.
fn mosaic_view<'a, S: Sample + Integer>(
    mosaic: &Mosaic,
    sites: &'a Image<S>,
) -> Result<MosaicRef<'a, S>> {
    let raster = mosaic.raster();
    let layout = MosaicLayout {
        width: raster.width,
        height: raster.height,
        pattern: mosaic.pattern(),
        significant_bits: mosaic.significant_bits(),
    };
    MosaicRef::new(layout, sites.stride(), sites.samples())
}

/// Registers this module's nodes, [`NODE`] and [`IMAGE_NODE`], and its workflow, [`ID`],
/// reading and recording `isp`'s sets.
pub fn register(r: &mut Registrar, isp: &Arc<Isp>) -> Result<()> {
    for image in [false, true] {
        let isp = isp.clone();
        r.node(Arc::new(FlatNode { isp, image }))?;
    }
    r.workflow(Arc::new(workflow::FlatWorkflow::new(isp.clone())?))
}

/// `recipe` with this module's step, `flat`, put in for previews of `shape`: after the dark,
/// before the frame is binned or resized, where the preview shows its format. An image's
/// step is told the bits its samples carry.
pub fn preview(_isp: &Isp, recipe: Recipe, shape: &Shape) -> Result<Recipe> {
    let Some(seam) = step::seam(shape.format) else {
        return Ok(recipe);
    };
    let mut parameters = serde_json::Map::new();
    let node = match seam.mosaic {
        true => NODE,
        false => {
            let bits = match shape.format {
                PixelFormat::Mono16 { significant_bits } => significant_bits,
                PixelFormat::Rgb16 => 16,
                _ => 8,
            };
            parameters.insert("significant_bits".to_owned(), bits.into());
            IMAGE_NODE
        }
    };
    Ok(step::put_in(recipe, seam, "flat", node, parameters))
}
