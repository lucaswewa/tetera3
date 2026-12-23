//! `tetera.jpeg`: an image of bytes, grey or RGB, as a JPEG, through `tetera-jpeg`'s
//! libjpeg-turbo, on the CPU. Its parameters are `tetera-jpeg`'s `Options`: `quality`, 1 to
//! 100, and `subsampling`, each its default when left out, 80 and 4:2:0, the live stream's.

use crate::step::given;
use std::sync::LazyLock;
use tetera_ext_api::core::{Error, Result};
use tetera_jpeg::{Options, Pixels};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Channels, Context, Descriptor, Encoded, Encoding, Node, PortSpec, PortType,
    SampleType, Step, Value, Version,
};

/// `tetera.jpeg`: an image of bytes as a JPEG.
#[derive(Debug, Clone, Copy)]
pub struct JpegNode;

static JPEG: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.jpeg",
        Version::new(1, 0, 0),
        "An image of bytes, grey or RGB, as a JPEG, through libjpeg-turbo on the CPU.",
    )
    .input(PortSpec::new(
        "image",
        PortType::Image {
            channels: None,
            sample: Some(SampleType::U8),
        },
        "The image, of 1 or 3 channels.",
    ))
    .output(PortSpec::new(
        "jpeg",
        PortType::Encoded {
            format: Encoding::Jpeg,
        },
        "It as a baseline JPEG, as browsers read it and an MJPEG stream carries it.",
    ))
    .parameters::<Options>()
    .live()
});

impl Node for JpegNode {
    fn descriptor(&self) -> &Descriptor {
        &JPEG
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let options: Options = parameters(params)?;
        options
            .check()
            .map_err(|e| wrong_at("/quality", e.message()))?;
        Ok(Box::new(JpegStep(options)))
    }
}

struct JpegStep(Options);

impl Step for JpegStep {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Image(AnyImage::U8(image))] = inputs else {
            return Err(given("tetera.jpeg", inputs));
        };
        let (w, h, stride) = (image.width(), image.height(), image.stride());
        let pixels = match image.channels() {
            Channels::One => Pixels::grey(image.samples(), w, h, stride)?,
            Channels::Three => Pixels::rgb(image.samples(), w, h, stride)?,
            other => {
                return Err(Error::invalid_argument(format!(
                    "a JPEG holds grey or RGB, not {other}: an image of 4 channels loses its \
                     alpha first"
                )));
            }
        };
        let bytes = tetera_jpeg::encode(pixels, self.0)?;
        Ok(vec![Value::Encoded(Encoded::new(Encoding::Jpeg, bytes))])
    }
}
