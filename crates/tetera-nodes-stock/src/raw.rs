//! Raw mosaics: binned, keeping their pattern; and made RGB, at half their size by the
//! superpixel, or at their own by demosaicing, bilinear or Malvar–He–Cutler's.
//!
//! - `tetera.bin`: a mosaic binned by 1 to 4, each site of the result the sum or the mean of
//!   the sites of its colour that it stands for.
//! - `tetera.superpixel`: RGB at half the size, a pixel for each 2 × 2 tile.
//! - `tetera.demosaic`: RGB at the mosaic's size.
//!
//! Each runs on the CPU through `tetera-imaging`, and on the GPU through its stock kernel,
//! its twin. RGB is in words, in the mosaic's own scale: a 12-bit mosaic gives values to
//! 4,095.

use crate::step::{Both, Twins, given, layout, mosaic_view, written};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::LazyLock;
use tetera_compute::CudaBackend;
use tetera_compute::kernels::stock::{Method, Rows, Word};
use tetera_ext_api::core::{Error, Result};
use tetera_imaging::{BinMode, Demosaic, Integer, MosaicLayout};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    Backends, Channels, Descriptor, Image, Mosaic, NoParameters, Node, PortSpec, PortType, Raster,
    RasterKind, Sample, SampleType, Sites, Step, Value, Version,
};

/// RGB in words.
const RGB16: PortType = PortType::Image {
    channels: Some(Channels::Three),
    sample: Some(SampleType::U16),
};

/// A raster of RGB in words, `width × height`.
fn rgb16(width: u32, height: u32) -> Raster {
    Raster {
        kind: RasterKind::Image {
            channels: Channels::Three,
            sample: SampleType::U16,
        },
        width,
        height,
    }
}

/// `tetera.bin`: a raw mosaic binned by 1 to 4, keeping its Bayer pattern.
#[derive(Debug, Clone, Copy)]
pub struct BinNode;

/// How `tetera.bin` combines a block's sites of one colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BinModeParameter {
    /// Their sum, in as many more significant bits as `factor²` values need, up to the
    /// sites' own.
    Sum,
    /// Their mean, rounded halves up, in the mosaic's own bits.
    #[default]
    Mean,
}

/// `tetera.bin`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BinParameters {
    /// The factor, 1 to 4: each 2 × 2 tile of the result stands for `factor × factor` of
    /// the mosaic's. 1 gives the mosaic as it is.
    #[schemars(range(min = 1, max = 4))]
    pub factor: u32,
    /// How the sites are combined: their mean when left out.
    #[serde(default)]
    pub mode: BinModeParameter,
}

static BIN: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.bin",
        Version::new(1, 0, 0),
        "A raw mosaic binned by 1 to 4, keeping its Bayer pattern.",
    )
    .input(PortSpec::new("raw", PortType::Raw, "The mosaic."))
    .output(PortSpec::new(
        "raw",
        PortType::Raw,
        "It binned, `factor` times fewer tiles each way: those left over at the right and the \
         bottom are left out.",
    ))
    .parameters::<BinParameters>()
    .backends(Backends::Both)
    .live()
});

impl Node for BinNode {
    fn descriptor(&self) -> &Descriptor {
        &BIN
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: BinParameters = parameters(params)?;
        if !(1..=4).contains(&p.factor) {
            return Err(wrong_at(
                "/factor",
                format!("binning is by 1 to 4, not {}", p.factor),
            ));
        }
        let mode = match p.mode {
            BinModeParameter::Sum => BinMode::Sum,
            BinModeParameter::Mean => BinMode::Mean,
        };
        Ok(Box::new(Both(BinStep {
            factor: p.factor,
            mode,
        })))
    }
}

struct BinStep {
    factor: u32,
    mode: BinMode,
}

/// The layout `layout` bins to, by `factor` in `mode`, its sites `bits` bits wide: refused if
/// a sum needs more bits than they have, or if no block of tiles is left.
fn binned(layout: &MosaicLayout, factor: u32, mode: BinMode, bits: u8) -> Result<MosaicLayout> {
    let binned = layout.binned(factor, mode)?;
    if binned.significant_bits > bits {
        return Err(Error::invalid_argument(format!(
            "sums of {factor} × {factor} sites of {} bits need {}, more than {bits}-bit sites \
             hold: bin by the mean",
            layout.significant_bits, binned.significant_bits
        )));
    }
    if binned.width == 0 || binned.height == 0 {
        return Err(Error::invalid_argument(format!(
            "a {} × {} mosaic has no block of {factor} × {factor} tiles to bin",
            layout.width, layout.height
        )));
    }
    Ok(binned)
}

impl BinStep {
    /// `mosaic`'s sites `sites` binned on the host.
    fn host<S>(&self, mosaic: &Mosaic, sites: &Image<S>) -> Result<Mosaic>
    where
        S: Sample + Integer,
        tetera_node_api::Sites: From<Image<S>>,
    {
        let to = binned(&layout(mosaic), self.factor, self.mode, S::BITS)?;
        let view = mosaic_view(mosaic, sites)?;
        let out = written(to.width, to.height, Channels::One, |out| {
            tetera_imaging::bin_into(view, self.factor, self.mode, out).map(drop)
        })?;
        Mosaic::new(mosaic.pattern(), to.significant_bits, out)
    }

    /// The mosaic `on_gpu`, of `S`s, binned on `gpu`.
    fn device<S: Word + Integer>(
        &self,
        gpu: &CudaBackend,
        on_gpu: &tetera_node_api::DeviceValue,
    ) -> Result<Value> {
        let raster = on_gpu.raster();
        let RasterKind::Raw {
            pattern,
            significant_bits,
            sample,
        } = raster.kind
        else {
            return Err(Error::internal(
                "tetera.bin was given a raster that isn't raw",
            ));
        };
        let from = MosaicLayout {
            width: raster.width,
            height: raster.height,
            pattern,
            significant_bits,
        };
        let to = binned(&from, self.factor, self.mode, <S as Word>::BITS)?;
        let mean = self.mode == BinMode::Mean;
        let (out, size) = gpu.stock().bin::<S>(Rows::of(on_gpu)?, self.factor, mean)?;
        if size != (to.width, to.height) {
            return Err(Error::internal(format!(
                "binning gave {} × {} sites, not {} × {}",
                size.0, size.1, to.width, to.height
            )));
        }
        let raster = Raster {
            kind: RasterKind::Raw {
                pattern,
                significant_bits: to.significant_bits,
                sample,
            },
            width: to.width,
            height: to.height,
        };
        let pitch = to.width as usize * size_of::<S>();
        Ok(Value::Device(out.into_value(raster, pitch)?))
    }
}

impl Twins for BinStep {
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Raw(mosaic)] = inputs else {
            return Err(given("tetera.bin", inputs));
        };
        if self.factor == 1 {
            return Ok(vec![Value::Raw(mosaic.clone())]);
        }
        let out = match mosaic.sites() {
            Sites::U8(sites) => self.host(mosaic, sites)?,
            Sites::U16(sites) => self.host(mosaic, sites)?,
        };
        Ok(vec![Value::Raw(out)])
    }

    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Device(on_gpu)] = inputs else {
            return Err(given("tetera.bin", inputs));
        };
        if self.factor == 1 {
            return Ok(vec![Value::Device(on_gpu.clone())]);
        }
        Ok(vec![match on_gpu.raster().sample() {
            SampleType::U8 => self.device::<u8>(gpu, on_gpu)?,
            _ => self.device::<u16>(gpu, on_gpu)?,
        }])
    }
}

/// `tetera.superpixel`: a raw mosaic as RGB at half its width and height, each pixel from
/// one 2 × 2 tile.
#[derive(Debug, Clone, Copy)]
pub struct SuperpixelNode;

static SUPERPIXEL: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.superpixel",
        Version::new(1, 0, 0),
        "A raw mosaic as RGB at half its width and height, each pixel from one 2 × 2 tile, \
         its greens averaged.",
    )
    .input(PortSpec::new("raw", PortType::Raw, "The mosaic."))
    .output(PortSpec::new(
        "image",
        RGB16,
        "Its superpixels, in words in the mosaic's own scale: an odd last column or row is \
         left out.",
    ))
    .backends(Backends::Both)
    .live()
});

impl Node for SuperpixelNode {
    fn descriptor(&self) -> &Descriptor {
        &SUPERPIXEL
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let NoParameters {} = parameters(params)?;
        Ok(Box::new(Both(SuperpixelStep)))
    }
}

struct SuperpixelStep;

/// The superpixel's size for a `width × height` mosaic, refused if it has no whole tile.
fn halved(width: u32, height: u32) -> Result<(u32, u32)> {
    if width < 2 || height < 2 {
        return Err(Error::invalid_argument(format!(
            "a {width} × {height} mosaic has no whole tile"
        )));
    }
    Ok((width / 2, height / 2))
}

impl Twins for SuperpixelStep {
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Raw(mosaic)] = inputs else {
            return Err(given("tetera.superpixel", inputs));
        };
        let raster = mosaic.raster();
        let (w, h) = halved(raster.width, raster.height)?;
        let image = match mosaic.sites() {
            Sites::U16(sites) => {
                let view = mosaic_view(mosaic, sites)?;
                written(w, h, Channels::Three, |out| {
                    tetera_imaging::superpixel_into(view, out)
                })?
            }
            Sites::U8(sites) => {
                // A byte's superpixel is a byte; the port carries words.
                let view = mosaic_view(mosaic, sites)?;
                let bytes: Image<u8> = written(w, h, Channels::Three, |out| {
                    tetera_imaging::superpixel_into(view, out)
                })?;
                let words = bytes.samples().iter().map(|&b| u16::from(b)).collect();
                Image::new(w, h, Channels::Three, words)?
            }
        };
        Ok(vec![image.into()])
    }

    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Device(on_gpu)] = inputs else {
            return Err(given("tetera.superpixel", inputs));
        };
        let raster = on_gpu.raster();
        let RasterKind::Raw { pattern, .. } = raster.kind else {
            return Err(given("tetera.superpixel", inputs));
        };
        let (w, h) = halved(raster.width, raster.height)?;
        let (out, _) = match raster.sample() {
            SampleType::U8 => gpu.stock().superpixel(Rows::<u8>::of(on_gpu)?, pattern)?,
            _ => gpu.stock().superpixel(Rows::<u16>::of(on_gpu)?, pattern)?,
        };
        let pitch = w as usize * 3 * size_of::<u16>();
        Ok(vec![Value::Device(out.into_value(rgb16(w, h), pitch)?)])
    }
}

/// `tetera.demosaic`: a raw mosaic to RGB of its size, by a choice of method.
#[derive(Debug, Clone, Copy)]
pub struct DemosaicNode;

/// How `tetera.demosaic` fills in each pixel's missing colours.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DemosaicMethod {
    /// Bilinear: each missing colour the mean of its nearest sites of that colour.
    Bilinear,
    /// Malvar, He and Cutler's: bilinear, corrected by the second difference of the site's
    /// own colour, which keeps edges sharper.
    #[default]
    MalvarHeCutler,
}

impl DemosaicMethod {
    /// The method, as `tetera-imaging` names it.
    pub fn on_cpu(self) -> Demosaic {
        match self {
            Self::Bilinear => Demosaic::Bilinear,
            Self::MalvarHeCutler => Demosaic::MalvarHeCutler,
        }
    }

    /// The method, as `tetera-compute`'s stock kernels name it.
    pub fn on_gpu(self) -> Method {
        match self {
            Self::Bilinear => Method::Bilinear,
            Self::MalvarHeCutler => Method::MalvarHeCutler,
        }
    }
}

/// `tetera.demosaic`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DemosaicParameters {
    /// The method: Malvar, He and Cutler's when left out.
    #[serde(default)]
    pub method: DemosaicMethod,
}

static DEMOSAIC: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.demosaic",
        Version::new(1, 0, 0),
        "A raw mosaic to RGB of its size, bilinear or by Malvar, He and Cutler's method.",
    )
    .input(PortSpec::new(
        "raw",
        PortType::Raw,
        "The mosaic, at least 2 × 2 for bilinear and 3 × 3 for Malvar–He–Cutler.",
    ))
    .output(PortSpec::new(
        "image",
        RGB16,
        "Its RGB, in words in the mosaic's own scale: a 12-bit mosaic gives values to 4,095.",
    ))
    .parameters::<DemosaicParameters>()
    .backends(Backends::Both)
    .live()
});

impl Node for DemosaicNode {
    fn descriptor(&self) -> &Descriptor {
        &DEMOSAIC
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: DemosaicParameters = parameters(params)?;
        Ok(Box::new(Both(DemosaicStep(p.method))))
    }
}

struct DemosaicStep(DemosaicMethod);

impl DemosaicStep {
    /// `mosaic`'s sites `sites` demosaiced on the host.
    fn host<S: Sample + Integer>(&self, mosaic: &Mosaic, sites: &Image<S>) -> Result<Image<u16>> {
        let view = mosaic_view(mosaic, sites)?;
        let raster = mosaic.raster();
        written(raster.width, raster.height, Channels::Three, |out| {
            tetera_imaging::demosaic_into(view, self.0.on_cpu(), out)
        })
    }
}

impl Twins for DemosaicStep {
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Raw(mosaic)] = inputs else {
            return Err(given("tetera.demosaic", inputs));
        };
        let image = match mosaic.sites() {
            Sites::U8(sites) => self.host(mosaic, sites)?,
            Sites::U16(sites) => self.host(mosaic, sites)?,
        };
        Ok(vec![image.into()])
    }

    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Device(on_gpu)] = inputs else {
            return Err(given("tetera.demosaic", inputs));
        };
        let raster = on_gpu.raster();
        let RasterKind::Raw {
            pattern,
            significant_bits,
            sample,
        } = raster.kind
        else {
            return Err(given("tetera.demosaic", inputs));
        };
        let method = self.0.on_gpu();
        let out = match sample {
            SampleType::U8 => {
                let rows = Rows::<u8>::of(on_gpu)?;
                gpu.stock()
                    .demosaic(rows, pattern, significant_bits, method)?
            }
            _ => {
                let rows = Rows::<u16>::of(on_gpu)?;
                gpu.stock()
                    .demosaic(rows, pattern, significant_bits, method)?
            }
        };
        let (w, h) = (raster.width, raster.height);
        let pitch = w as usize * 3 * size_of::<u16>();
        Ok(vec![Value::Device(out.into_value(rgb16(w, h), pitch)?)])
    }
}
