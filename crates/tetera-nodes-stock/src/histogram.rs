//! Histograms, on the CPU, as `tetera-imaging`'s `Histograms` counts them: their bins split
//! `0..=full_scale` evenly, and value `v` falls in bin `min(v, full_scale) × bins /
//! (full_scale + 1)`.
//!
//! - `tetera.histogram`: an image's, one for each channel, to a full scale of its choosing;
//! - `tetera.raw_histogram`: a raw mosaic's, red's, green's and blue's, its two greens in
//!   one, to its full scale.
//!
//! Each gives a table: `full_scale`, `bins`, and `counts`, a list of counts, bin by bin, for
//! each channel or colour.

use crate::step::{given, mosaic_view, no_floats, view};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::LazyLock;
use tetera_ext_api::core::Result;
use tetera_imaging::{Histograms, Integer};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Context, Descriptor, Image, Node, PortSpec, PortType, Sample, Sites, Step, Table,
    Value, Version,
};

/// The bins unless a recipe says.
fn default_bins() -> u32 {
    256
}

/// The most bins: one for each 16-bit value.
const MOST_BINS: u32 = 65_536;

/// Checks `bins` is 1 to [`MOST_BINS`].
fn check_bins(bins: u32) -> Result<()> {
    if !(1..=MOST_BINS).contains(&bins) {
        return Err(wrong_at(
            "/bins",
            format!("a histogram has 1 to {MOST_BINS} bins, not {bins}"),
        ));
    }
    Ok(())
}

/// `histograms` as a table.
fn table(histograms: &Histograms) -> Table {
    let mut table = Table::new();
    table.insert("full_scale".into(), histograms.full_scale().into());
    table.insert("bins".into(), histograms.bins().into());
    let counts: Vec<serde_json::Value> = (histograms.all().iter())
        .map(|counts| counts.as_slice().into())
        .collect();
    table.insert("counts".into(), counts.into());
    table
}

/// `tetera.histogram`: an image's histogram for each channel.
#[derive(Debug, Clone, Copy)]
pub struct HistogramNode;

/// `tetera.histogram`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistogramParameters {
    /// Bins in each histogram, 1 to 65,536, and at most one for each value to the full
    /// scale: 256 when left out.
    #[serde(default = "default_bins")]
    #[schemars(range(min = 1, max = 65_536))]
    pub bins: u32,
    /// The largest value counted, where the last bin ends: samples above it count in it.
    /// When left out, the largest the image's samples hold, 255 or 65,535; a 12-bit
    /// camera's is 4,095.
    #[serde(default)]
    pub full_scale: Option<u16>,
}

static HISTOGRAM: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.histogram",
        Version::new(1, 0, 0),
        "An image's histogram for each channel.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The image, of u8 or u16.",
    ))
    .output(PortSpec::new(
        "table",
        PortType::Table,
        "`full_scale` and `bins`, and `counts`: for each channel, its counts, bin by bin.",
    ))
    .parameters::<HistogramParameters>()
    .live()
});

impl Node for HistogramNode {
    fn descriptor(&self) -> &Descriptor {
        &HISTOGRAM
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: HistogramParameters = parameters(params)?;
        check_bins(p.bins)?;
        Ok(Box::new(p))
    }
}

impl HistogramParameters {
    /// The histograms of `image`.
    fn of<T: Sample + Integer>(&self, image: &Image<T>) -> Result<Table> {
        let most: u32 = T::MAX.into();
        let full_scale = self.full_scale.unwrap_or(most as u16);
        let histograms = Histograms::of_image(view(image)?, full_scale, self.bins as usize)?;
        Ok(table(&histograms))
    }
}

impl Step for HistogramParameters {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(image)] = inputs else {
            return Err(given("tetera.histogram", inputs));
        };
        let table = match image {
            AnyImage::U8(i) => self.of(i)?,
            AnyImage::U16(i) => self.of(i)?,
            _ => return Err(no_floats("tetera.histogram")),
        };
        Ok(vec![Value::Table(table)])
    }
}

/// `tetera.raw_histogram`: a raw mosaic's histograms, of red, green and blue.
#[derive(Debug, Clone, Copy)]
pub struct RawHistogramNode;

/// `tetera.raw_histogram`'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RawHistogramParameters {
    /// Bins in each histogram, 1 to 65,536, and at most one for each value to the mosaic's
    /// full scale: 256 when left out.
    #[serde(default = "default_bins")]
    #[schemars(range(min = 1, max = 65_536))]
    pub bins: u32,
}

static RAW_HISTOGRAM: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.raw_histogram",
        Version::new(1, 0, 0),
        "A raw mosaic's histograms of red, green and blue, to its full scale.",
    )
    .input(PortSpec::new("raw", PortType::Raw, "The mosaic."))
    .output(PortSpec::new(
        "table",
        PortType::Table,
        "`full_scale`, the mosaic's, and `bins`, and `counts`: red's, green's and blue's, bin \
         by bin, both greens in green's.",
    ))
    .parameters::<RawHistogramParameters>()
    .live()
});

impl Node for RawHistogramNode {
    fn descriptor(&self) -> &Descriptor {
        &RAW_HISTOGRAM
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: RawHistogramParameters = parameters(params)?;
        check_bins(p.bins)?;
        Ok(Box::new(p))
    }
}

impl Step for RawHistogramParameters {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Raw(mosaic)] = inputs else {
            return Err(given("tetera.raw_histogram", inputs));
        };
        let bins = self.bins as usize;
        let histograms = match mosaic.sites() {
            Sites::U8(sites) => Histograms::of_mosaic(mosaic_view(mosaic, sites)?, bins)?,
            Sites::U16(sites) => Histograms::of_mosaic(mosaic_view(mosaic, sites)?, bins)?,
        };
        Ok(vec![Value::Table(table(&histograms))])
    }
}
