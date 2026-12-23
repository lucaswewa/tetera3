//! What the stock nodes' steps share: where a step runs, what it says when it is given what
//! its node doesn't take, and the views `tetera-imaging` reads and writes, of the nodes'
//! values.

use tetera_compute::CudaBackend;
use tetera_ext_api::core::{Error, Result};
use tetera_imaging::{ImageMut, ImageRef, Integer, MosaicLayout, MosaicRef};
use tetera_node_api::{Channels, Context, Gpu, Image, Mosaic, Sample, Step, Value};

/// A step with a twin on each backend: on the host, through `tetera-imaging`; and on a CUDA
/// device, through `tetera-compute`'s stock kernels.
pub(crate) trait Twins: Send {
    /// Its outputs from `inputs`, all on the host.
    fn cpu(&mut self, inputs: &[&Value]) -> Result<Vec<Value>>;

    /// Its outputs from `inputs`, its rasters on `gpu`, and its raster outputs given there.
    fn cuda(&mut self, gpu: &CudaBackend, inputs: &[&Value]) -> Result<Vec<Value>>;
}

/// A step that runs where its context says: on the CPU; on a CUDA device, by its kernels;
/// and on any other GPU by its CPU twin, its rasters copied to the host and back by that
/// GPU, so that it keeps the step's contract wherever it runs.
pub(crate) struct Both<T>(pub(crate) T);

impl<T: Twins> Step for Both<T> {
    fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let Some(gpu) = context.gpu() else {
            return self.0.cpu(inputs);
        };
        match CudaBackend::from_gpu(gpu) {
            Some(cuda) => self.0.cuda(cuda, inputs),
            None => through_host(gpu, inputs, |host| self.0.cpu(host)),
        }
    }
}

/// `twin` run on the host for a step on `gpu`, which isn't a CUDA device: the rasters among
/// `inputs` copied from it, and those among the outputs copied to it.
fn through_host(
    gpu: &dyn Gpu,
    inputs: &[&Value],
    twin: impl FnOnce(&[&Value]) -> Result<Vec<Value>>,
) -> Result<Vec<Value>> {
    let host = (inputs.iter())
        .map(|value| match value {
            Value::Device(on_gpu) => gpu.download(on_gpu),
            other => Ok((*other).clone()),
        })
        .collect::<Result<Vec<Value>>>()?;
    let host: Vec<&Value> = host.iter().collect();
    (twin(&host)?.into_iter())
        .map(|value| match value.raster() {
            Some(_) => gpu.upload(&value).map(Value::Device),
            None => Ok(value),
        })
        .collect()
}

/// What a step given something its node doesn't take says: the checks before a step runs
/// promise it never is, so it is a bug.
pub(crate) fn given(node: &str, inputs: &[&Value]) -> Error {
    let what: Vec<String> = inputs.iter().map(|v| v.port_type().to_string()).collect();
    let on = match inputs.iter().any(|v| v.on_gpu()) {
        true => ", on a GPU",
        false => "",
    };
    Error::internal(format!("{node} was given {}{on}", what.join(" and ")))
}

/// What a node that takes integers says of an image of floats.
pub(crate) fn no_floats(node: &str) -> Error {
    Error::invalid_argument(format!("{node} takes images of u8 or u16, not f32"))
}

/// `image`, as `tetera-imaging` reads it.
pub(crate) fn view<T>(image: &Image<T>) -> Result<ImageRef<'_, T>>
where
    T: Sample + tetera_imaging::Sample,
{
    let channels = image.channels().count() as u8;
    ImageRef::new(
        image.width(),
        image.height(),
        channels,
        image.stride(),
        image.samples(),
    )
}

/// The sites `sites` of `mosaic`, as `tetera-imaging` reads them.
pub(crate) fn mosaic_view<'a, S>(mosaic: &Mosaic, sites: &'a Image<S>) -> Result<MosaicRef<'a, S>>
where
    S: Sample + Integer,
{
    let layout = layout(mosaic);
    MosaicRef::new(layout, sites.stride(), sites.samples())
}

/// `mosaic`'s shape, as `tetera-imaging` has it.
pub(crate) fn layout(mosaic: &Mosaic) -> MosaicLayout {
    let raster = mosaic.raster();
    MosaicLayout {
        width: raster.width,
        height: raster.height,
        pattern: mosaic.pattern(),
        significant_bits: mosaic.significant_bits(),
    }
}

/// An image of `width × height` pixels of `channels`, its rows packed, as `fill` writes it.
pub(crate) fn written<T>(
    width: u32,
    height: u32,
    channels: Channels,
    fill: impl FnOnce(ImageMut<'_, T>) -> Result<()>,
) -> Result<Image<T>>
where
    T: Sample + tetera_imaging::Sample,
{
    let n = width as usize * height as usize * channels.count();
    let mut samples = vec![T::default(); n];
    fill(ImageMut::packed(
        width,
        height,
        channels.count() as u8,
        &mut samples,
    )?)?;
    Image::new(width, height, channels, samples)
}
