//! `tetera.resize`: an image resized to any size, area averaging to shrink and bilinear to
//! enlarge, as `tetera-imaging`'s `resize` does it, on the CPU or by its kernel on the GPU.
//! The size a preview takes in its viewport is `tetera-imaging`'s `fit`.

use crate::step::{Both, Twins, given, no_floats, view, written};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::LazyLock;
use tetera_compute::CudaBackend;
use tetera_compute::kernels::stock::{Axis, ResizeTables, Rows, Word};
use tetera_ext_api::core::Result;
use tetera_imaging::{Integer, Resize, ResizeAxis};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Backends, Descriptor, DeviceValue, Image, Node, PortSpec, PortType, Raster,
    RasterKind, Sample, SampleType, Step, Value, Version,
};

/// `tetera.resize`: an image resized, area averaging to shrink, bilinear to enlarge.
#[derive(Debug, Clone, Copy)]
pub struct ResizeNode;

/// `tetera.resize`'s parameters: the size out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResizeParameters {
    /// Its width, at least 1.
    #[schemars(range(min = 1))]
    pub width: u32,
    /// Its height, at least 1.
    #[schemars(range(min = 1))]
    pub height: u32,
}

static RESIZE: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.resize",
        Version::new(1, 0, 0),
        "An image resized: area averaging to shrink, bilinear to enlarge.",
    )
    .input(PortSpec::new(
        "image",
        PortType::ANY_IMAGE,
        "The image, of u8 or u16.",
    ))
    .output(
        PortSpec::new(
            "image",
            PortType::ANY_IMAGE,
            "It resized, its channels kept; as it is, when it is that size already.",
        )
        .following("image"),
    )
    .parameters::<ResizeParameters>()
    .backends(Backends::Both)
    .live()
});

impl Node for ResizeNode {
    fn descriptor(&self) -> &Descriptor {
        &RESIZE
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: ResizeParameters = parameters(params)?;
        if p.width == 0 || p.height == 0 {
            return Err(wrong_at(
                if p.width == 0 { "/width" } else { "/height" },
                format!(
                    "an image resizes to at least 1 × 1, not {} × {}",
                    p.width, p.height
                ),
            ));
        }
        Ok(Box::new(Both(ResizeStep {
            to: (p.width, p.height),
            plan: None,
            tables: None,
        })))
    }
}

/// A resize to one size: its plan, made for the size that comes in, and that plan's tables
/// on the GPU, both kept while that size keeps coming.
struct ResizeStep {
    to: (u32, u32),
    plan: Option<Resize>,
    tables: Option<ResizeTables>,
}

/// `axis` as the stock kernel takes it.
fn axis(axis: &ResizeAxis) -> Axis<'_> {
    Axis {
        input: axis.input(),
        output: axis.output(),
        taps: axis.taps(),
        start: axis.start(),
        weights: axis.weights(),
    }
}

impl ResizeStep {
    /// The plan from `size`, made now if the size has changed.
    fn plan(&mut self, size: (u32, u32)) -> Result<&Resize> {
        if self.plan.as_ref().is_none_or(|p| p.input() != size) {
            self.plan = Some(Resize::new(size.0, size.1, self.to.0, self.to.1)?);
            self.tables = None;
        }
        Ok(self.plan.as_ref().expect("made above"))
    }

    /// `image` resized on the host.
    fn host<T: Sample + Integer>(&mut self, image: &Image<T>) -> Result<Image<T>> {
        let plan = self.plan((image.width(), image.height()))?;
        let input = view(image)?;
        let (w, h) = plan.output();
        written(w, h, image.channels(), |out| {
            tetera_imaging::resize_into(input, plan, out)
        })
    }

    /// The image `on_gpu`, of `T`s, resized on `gpu`.
    fn device<T: Word>(&mut self, gpu: &CudaBackend, on_gpu: &DeviceValue) -> Result<Value> {
        let raster = on_gpu.raster();
        self.plan((raster.width, raster.height))?;
        if self.tables.is_none() {
            let plan = self.plan.as_ref().expect("made above");
            self.tables = Some(ResizeTables::upload(gpu, axis(&plan.x), axis(&plan.y))?);
        }
        let tables = self.tables.as_ref().expect("made above");
        let out = gpu.stock().resize(Rows::<T>::of(on_gpu)?, tables)?;
        let (w, h) = tables.output();
        let raster = Raster {
            width: w,
            height: h,
            ..raster
        };
        let pitch = w as usize * raster.channels().count() * size_of::<T>();
        Ok(Value::Device(out.into_value(raster, pitch)?))
    }
}

impl Twins for ResizeStep {
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(image)] = inputs else {
            return Err(given("tetera.resize", inputs));
        };
        let raster = image.raster();
        if (raster.width, raster.height) == self.to {
            return Ok(vec![inputs[0].clone()]);
        }
        Ok(vec![match image {
            AnyImage::U8(i) => self.host(i)?.into(),
            AnyImage::U16(i) => self.host(i)?.into(),
            _ => return Err(no_floats("tetera.resize")),
        }])
    }

    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Device(on_gpu)] = inputs else {
            return Err(given("tetera.resize", inputs));
        };
        let raster = on_gpu.raster();
        let RasterKind::Image { sample, .. } = raster.kind else {
            return Err(given("tetera.resize", inputs));
        };
        if (raster.width, raster.height) == self.to {
            return Ok(vec![inputs[0].clone()]);
        }
        Ok(vec![match sample {
            SampleType::U8 => self.device::<u8>(gpu, on_gpu)?,
            SampleType::U16 => self.device::<u16>(gpu, on_gpu)?,
            _ => return Err(no_floats("tetera.resize")),
        }])
    }
}
