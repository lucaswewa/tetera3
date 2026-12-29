//! Master darks (P3.06): the workflow [`ID`], frames averaged with the light off at each
//! exposure and gain the camera is used at; and the nodes [`NODE`], on a raw mosaic, and
//! [`IMAGE_NODE`], on grey and RGB, which subtract the current set's from each frame.
//!
//! A node subtracts the set's master dark of the camera's exposure and gain now, within
//! [`EXPOSURE_TOLERANCE`](tetera_store::calibration::EXPOSURE_TOLERANCE) of its exposure,
//! the nearest first, sample by sample, clamped at zero: the sensor's offset, its hot pixels
//! and its dark current go. A frame of an exposure or gain the set has no dark for passes
//! through as it came. On a CUDA device, `tetera-compute`'s kernel does it, bit for bit as on
//! the host.

pub(crate) mod frames;
mod workflow;

pub use workflow::{DarkReport, DarkSettings, DarkTaken, MOST_FRAMES};

use crate::Isp;
use crate::step::{self, Correcting, Correction, pitch, view, written};
use std::sync::{Arc, LazyLock};
use tetera_acquire::Shape;
use tetera_compute::CudaBackend;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::node::node::parameters;
use tetera_ext_api::node::{
    AnyImage, Backends, Descriptor, DeviceValue, Image, Mosaic, NoParameters, Node, PortSpec,
    PortType, Raster, Recipe, Sample, SampleType, Sites, Step, Value, Version as NodeVersion,
};
use tetera_imaging::Integer;
use tetera_imaging::correct;
use tetera_store::calibration::{Calibrations, Master, Version};

/// The workflow's ID, which names its Thing and its jobs' kind.
pub const ID: &str = "dark";

/// The node that subtracts a master dark from a raw mosaic.
pub const NODE: &str = "tetera.isp.dark";

/// The node that subtracts a master dark from an image, grey or RGB.
pub const IMAGE_NODE: &str = "tetera.isp.dark_image";

/// What the nodes say they do.
const SUMMARY: &str = "The current calibration set's master dark of the camera's exposure and \
                       gain subtracted, clamped at zero: the frame as it came where the set has \
                       none.";

static DARK: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(NODE, NodeVersion::new(1, 0, 0), SUMMARY)
        .input(PortSpec::new("raw", PortType::Raw, "The camera's mosaic."))
        .output(PortSpec::new(
            "raw",
            PortType::Raw,
            "It less its dark, in the same pattern and bits.",
        ))
        .parameters::<NoParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

static DARK_IMAGE: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(IMAGE_NODE, NodeVersion::new(1, 0, 0), SUMMARY)
        .input(PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "The camera's image, grey or RGB, of bytes or words.",
        ))
        .output(
            PortSpec::new(
                "image",
                PortType::ANY_IMAGE,
                "It less its dark, of the same channels and samples.",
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
        .parameters::<NoParameters>()
        .backends(Backends::Both)
        .live()
        .stateful()
});

/// `tetera.isp.dark` or `tetera.isp.dark_image`, over the ISP's sets.
struct DarkNode {
    isp: Arc<Isp>,
    image: bool,
}

impl Node for DarkNode {
    fn descriptor(&self) -> &Descriptor {
        match self.image {
            true => &DARK_IMAGE,
            false => &DARK,
        }
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let NoParameters {} = parameters(params)?;
        let node = match self.image {
            true => IMAGE_NODE,
            false => NODE,
        };
        let step = Correcting::new(node, self.isp.clone(), Dark, self.image);
        Ok(Box::new(step))
    }
}

/// Dark subtraction: the current set's master dark of the camera's exposure and gain.
pub(crate) struct Dark;

impl Correction for Dark {
    type Picked = Vec<Master>;

    fn pick(&self, version: &Version, now: &crate::Now) -> Option<Vec<Master>> {
        let dark = version.dark_for(now.exposure_ms, now.gain)?;
        Some(vec![dark.master])
    }

    fn fits(&self, picked: &Vec<Master>, raster: Raster) -> bool {
        step::of_raster(picked, raster)
    }

    fn prepare(&self, sets: &Calibrations, set: u32, picked: &Vec<Master>) -> Result<Value> {
        let [master] = picked.as_slice() else {
            return Err(Error::internal("a dark is one master"));
        };
        sets.master(set, master)
    }

    fn cpu(&self, frame: &Value, dark: &Value) -> Result<Value> {
        subtracted(frame, dark)
    }

    fn cuda(&self, gpu: &CudaBackend, frame: &DeviceValue, dark: &DeviceValue) -> Result<Value> {
        let raster = frame.raster();
        let kernels = gpu.correct();
        let pitch = pitch(raster);
        let out = match raster.sample() {
            SampleType::U8 => kernels
                .subtract::<u8>(frame, dark)?
                .into_value(raster, pitch)?,
            SampleType::U16 => kernels
                .subtract::<u16>(frame, dark)?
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

/// `frame` less `dark`, sample by sample, clamped at zero, on the host: a raw mosaic, or an
/// image of bytes or words, the two of one raster.
pub(crate) fn subtracted(frame: &Value, dark: &Value) -> Result<Value> {
    let unlike = || {
        Error::invalid_argument(format!(
            "a dark of {} for a frame of {}",
            dark.port_type(),
            frame.port_type()
        ))
    };
    match (frame, dark) {
        (Value::Raw(f), Value::Raw(d)) => {
            let sites = match (f.sites(), d.sites()) {
                (Sites::U8(a), Sites::U8(b)) => Sites::from(less(a, b)?),
                (Sites::U16(a), Sites::U16(b)) => Sites::from(less(a, b)?),
                _ => return Err(unlike()),
            };
            Mosaic::new(f.pattern(), f.significant_bits(), sites).map(Value::Raw)
        }
        (Value::Image(AnyImage::U8(a)), Value::Image(AnyImage::U8(b))) => Ok(less(a, b)?.into()),
        (Value::Image(AnyImage::U16(a)), Value::Image(AnyImage::U16(b))) => Ok(less(a, b)?.into()),
        _ => Err(unlike()),
    }
}

/// `frame` less `dark`, sample by sample, clamped at zero.
fn less<T: Sample + Integer>(frame: &Image<T>, dark: &Image<T>) -> Result<Image<T>> {
    let (f, d) = (view(frame)?, view(dark)?);
    let (w, h, channels) = (frame.width(), frame.height(), frame.channels());
    written(w, h, channels, |out| correct::subtract_into(f, d, out))
}

/// Registers this module's nodes, [`NODE`] and [`IMAGE_NODE`], and its workflow, [`ID`],
/// reading and recording `isp`'s sets.
pub fn register(r: &mut Registrar, isp: &Arc<Isp>) -> Result<()> {
    for image in [false, true] {
        let isp = isp.clone();
        r.node(Arc::new(DarkNode { isp, image }))?;
    }
    r.workflow(Arc::new(workflow::DarkWorkflow::new(isp.clone())?))
}

/// `recipe` with this module's step, `dark`, put in for previews of `shape`: before the
/// frame is binned or resized, where the preview shows its format.
pub fn preview(_isp: &Isp, recipe: Recipe, shape: &Shape) -> Result<Recipe> {
    let Some(seam) = step::seam(shape.format) else {
        return Ok(recipe);
    };
    let node = match seam.mosaic {
        true => NODE,
        false => IMAGE_NODE,
    };
    Ok(step::put_in(
        recipe,
        seam,
        "dark",
        node,
        serde_json::Map::new(),
    ))
}
