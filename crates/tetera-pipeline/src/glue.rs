//! The glue nodes, which any recipe may use, live or in batches, on the CPU:
//!
//! - `tetera.crop`: the part of an image inside a rectangle;
//! - `tetera.statistics`: the pixels of an image, and each channel's mean, standard
//!   deviation, least and greatest value.
//!
//! They are registered by [`register`], as the server installs this crate (ADR-0015).

use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Error, Result};
use tetera_node_api::node::{parameters, wrong_at};
use tetera_node_api::{
    AnyImage, Context, Descriptor, Image, NoParameters, Node, PortSpec, PortType, Sample, Step,
    Table, Value, Version,
};

/// The glue nodes.
pub fn nodes() -> Vec<Arc<dyn Node>> {
    vec![Arc::new(Crop), Arc::new(Statistics)]
}

/// Registers the glue nodes, as the server installs this crate: as the extension
/// `tetera.pipeline` (ADR-0015).
pub fn register(r: &mut Registrar) -> Result<()> {
    nodes().into_iter().try_for_each(|node| r.node(node))
}

/// `tetera.crop`: the part of an image inside a rectangle.
#[derive(Debug, Clone, Copy)]
pub struct Crop;

/// `tetera.crop`'s parameters: the rectangle, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CropParameters {
    /// Its first column.
    pub x: u32,
    /// Its first row.
    pub y: u32,
    /// Its width, at least 1.
    pub width: u32,
    /// Its height, at least 1.
    pub height: u32,
}

static CROP: LazyLock<Descriptor> = LazyLock::new(|| {
    let part = "Its part inside the rectangle.";
    Descriptor::new(
        "tetera.crop",
        Version::new(1, 0, 0),
        "The part of an image inside a rectangle.",
    )
    .input(PortSpec::new("image", PortType::ANY_IMAGE, "The image."))
    .output(PortSpec::new("image", PortType::ANY_IMAGE, part).following("image"))
    .parameters::<CropParameters>()
    .live()
});

impl Node for Crop {
    fn descriptor(&self) -> &Descriptor {
        &CROP
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let p: CropParameters = parameters(params)?;
        if p.width == 0 || p.height == 0 {
            return Err(wrong_at(
                if p.width == 0 { "/width" } else { "/height" },
                format!("a crop is at least 1 × 1, not {} × {}", p.width, p.height),
            ));
        }
        Ok(Box::new(CropStep(p)))
    }
}

struct CropStep(CropParameters);

/// `image`'s part inside `rect`, or why it doesn't fit.
fn crop<T: Sample>(image: &Image<T>, rect: &CropParameters) -> Result<Image<T>> {
    let fits =
        |start: u32, len: u32, size: u32| start.checked_add(len).is_some_and(|end| end <= size);
    if !fits(rect.x, rect.width, image.width()) || !fits(rect.y, rect.height, image.height()) {
        return Err(Error::invalid_argument(format!(
            "a crop of {} × {} at ({}, {}) runs past the {} × {} image",
            rect.width,
            rect.height,
            rect.x,
            rect.y,
            image.width(),
            image.height()
        )));
    }
    let c = image.channels().count();
    let (from, to) = (rect.x as usize * c, (rect.x + rect.width) as usize * c);
    let mut samples = Vec::with_capacity(rect.width as usize * rect.height as usize * c);
    for y in rect.y..rect.y + rect.height {
        samples.extend_from_slice(&image.row(y)[from..to]);
    }
    Image::new(rect.width, rect.height, image.channels(), samples)
}

impl Step for CropStep {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let rect = &self.0;
        Ok(vec![match inputs {
            [Value::Image(AnyImage::U8(i))] => crop(i, rect)?.into(),
            [Value::Image(AnyImage::U16(i))] => crop(i, rect)?.into(),
            [Value::Image(AnyImage::F32(i))] => crop(i, rect)?.into(),
            _ => return Err(given("crop", inputs)),
        }])
    }
}

/// What a node given something other than an image of the host says.
fn given(node: &str, inputs: &[&Value]) -> Error {
    let what: Vec<String> = inputs.iter().map(|v| v.port_type().to_string()).collect();
    let on = match inputs.iter().any(|v| v.on_gpu()) {
        true => ", on a GPU",
        false => "",
    };
    Error::internal(format!("{node} was given {}{on}", what.join(" and ")))
}

/// `tetera.statistics`: the pixels of an image, and each channel's mean, standard
/// deviation, least and greatest value.
#[derive(Debug, Clone, Copy)]
pub struct Statistics;

static STATISTICS: LazyLock<Descriptor> = LazyLock::new(|| {
    Descriptor::new(
        "tetera.statistics",
        Version::new(1, 0, 0),
        "The pixels of an image, and each channel's mean, standard deviation, least and \
         greatest value.",
    )
    .input(PortSpec::new("image", PortType::ANY_IMAGE, "The image."))
    .output(PortSpec::new(
        "table",
        PortType::Table,
        "`pixels`, the pixels counted; and `mean`, `std`, `min` and `max`, each a list of a \
         number for each channel. A channel with a sample that isn't a number has a `null` \
         mean and standard deviation.",
    ))
    .live()
});

impl Node for Statistics {
    fn descriptor(&self) -> &Descriptor {
        &STATISTICS
    }

    fn prepare(&self, params: &serde_json::Value) -> Result<Box<dyn Step>> {
        let NoParameters {} = parameters(params)?;
        Ok(Box::new(Statistics))
    }
}

/// `image`'s statistics, as [`Statistics`] gives them.
fn statistics<T: Sample + Into<f64>>(image: &Image<T>) -> Table {
    let c = image.channels().count();
    let mut sum = vec![0.0; c];
    let mut squares = vec![0.0; c];
    let mut min = vec![f64::INFINITY; c];
    let mut max = vec![f64::NEG_INFINITY; c];
    for row in image.rows() {
        for pixel in row.chunks_exact(c) {
            for (k, &sample) in pixel.iter().enumerate() {
                let v: f64 = sample.into();
                sum[k] += v;
                squares[k] += v * v;
                min[k] = min[k].min(v);
                max[k] = max[k].max(v);
            }
        }
    }
    let pixels = u64::from(image.width()) * u64::from(image.height());
    let n = pixels as f64;
    let mean: Vec<f64> = sum.iter().map(|s| s / n).collect();
    // Rounding may take a variance of nothing just under zero; a NaN stays one.
    let std: Vec<f64> = (squares.iter().zip(&mean))
        .map(|(q, m)| q / n - m * m)
        .map(|variance| if variance < 0.0 { 0.0 } else { variance.sqrt() })
        .collect();
    let mut table = Table::new();
    table.insert("pixels".into(), pixels.into());
    table.insert("mean".into(), mean.into());
    table.insert("std".into(), std.into());
    table.insert("min".into(), min.into());
    table.insert("max".into(), max.into());
    table
}

impl Step for Statistics {
    fn run(&mut self, _: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let table = match inputs {
            [Value::Image(AnyImage::U8(i))] => statistics(i),
            [Value::Image(AnyImage::U16(i))] => statistics(i),
            [Value::Image(AnyImage::F32(i))] => statistics(i),
            _ => return Err(given("statistics", inputs)),
        };
        Ok(vec![Value::Table(table)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_node_api::node::{pointer_of, run_once};
    use tetera_node_api::{Channels, DeviceBuffer, DeviceValue, SampleType};

    fn run(node: &dyn Node, params: serde_json::Value, input: Value) -> Result<Vec<Value>> {
        run_once(node, &params, &Context::cpu(), &[&input])
    }

    fn image<T: Sample>(width: u32, height: u32, channels: Channels, samples: Vec<T>) -> Value
    where
        Value: From<Image<T>>,
    {
        Image::new(width, height, channels, samples).unwrap().into()
    }

    fn table(out: &[Value]) -> &Table {
        let [Value::Table(t)] = out else {
            panic!("a table, not {out:?}")
        };
        t
    }

    #[test]
    fn the_glue_nodes_are_sound_and_register() {
        for node in nodes() {
            node.descriptor().check().unwrap();
            assert!(
                node.descriptor().live,
                "{} may run live",
                node.descriptor().id
            );
        }
        let mut registrar = Registrar::new();
        let about = tetera_ext_api::About::new("tetera.pipeline", "Glue", Version::new(0, 1, 0));
        registrar
            .install(&tetera_ext_api::extension::from_fn(about, register))
            .unwrap();
        let ids: Vec<&str> = registrar.nodes().iter().map(|(id, _, _)| id).collect();
        assert_eq!(ids, ["tetera.crop", "tetera.statistics"]);
    }

    #[test]
    fn crop_takes_the_rectangle_of_any_image() {
        // A 4 × 3 image of 3 channels, each sample its index.
        let colour = image(4, 3, Channels::Three, (0..36u16).collect());
        let out = run(
            &Crop,
            json!({"x": 1, "y": 1, "width": 2, "height": 2}),
            colour,
        )
        .unwrap();
        let expected = (15..21u16).chain(27..33).collect();
        assert_eq!(out, [image(2, 2, Channels::Three, expected)]);
        let grey = image(3, 1, Channels::One, vec![1.0f32, 2.0, 3.0]);
        let out = run(
            &Crop,
            json!({"x": 2, "y": 0, "width": 1, "height": 1}),
            grey,
        )
        .unwrap();
        assert_eq!(out, [image(1, 1, Channels::One, vec![3.0f32])]);
        let bytes = image(2, 2, Channels::One, vec![1u8, 2, 3, 4]);
        let whole = run(
            &Crop,
            json!({"x": 0, "y": 0, "width": 2, "height": 2}),
            bytes.clone(),
        );
        assert_eq!(whole.unwrap(), [bytes]);
    }

    #[test]
    fn crop_reads_rows_by_their_stride() {
        // Two rows of three samples, each padded to five.
        let padded = Image::with_stride(3, 2, Channels::One, 5, vec![1u8, 2, 3, 0, 0, 4, 5, 6])
            .unwrap()
            .into();
        let out = run(
            &Crop,
            json!({"x": 1, "y": 0, "width": 2, "height": 2}),
            padded,
        )
        .unwrap();
        assert_eq!(out, [image(2, 2, Channels::One, vec![2u8, 3, 5, 6])]);
    }

    #[test]
    fn crop_refuses_an_empty_rectangle_or_one_past_the_image() {
        let grey = || image(4, 3, Channels::One, vec![0u8; 12]);
        let err = |p| run(&Crop, p, grey()).unwrap_err();
        let empty = err(json!({"x": 0, "y": 0, "width": 0, "height": 2}));
        assert_eq!(empty.to_string(), "a crop is at least 1 × 1, not 0 × 2");
        assert_eq!(pointer_of(&empty), Some("/width"));
        let flat = err(json!({"x": 0, "y": 0, "width": 2, "height": 0}));
        assert_eq!(pointer_of(&flat), Some("/height"));
        assert_eq!(
            err(json!({"x": 3, "y": 0, "width": 2, "height": 1})).to_string(),
            "a crop of 2 × 1 at (3, 0) runs past the 4 × 3 image"
        );
        let low = err(json!({"x": 0, "y": 2, "width": 1, "height": 2}));
        assert!(low.to_string().contains("runs past"), "{low}");
        let far = err(json!({"x": u32::MAX, "y": 0, "width": 2, "height": 1}));
        assert!(far.to_string().contains("runs past"), "{far}");
        let short = err(json!({"x": 0, "y": 0, "width": 1}));
        assert!(
            short.to_string().contains("missing field `height`"),
            "{short}"
        );
        let extra = err(json!({"x": 0, "y": 0, "width": 1, "height": 1, "depth": 1}));
        assert!(
            extra.to_string().contains("unknown field `depth`"),
            "{extra}"
        );
        let corner = json!({"x": 3, "y": 2, "width": 1, "height": 1});
        assert!(run(&Crop, corner, grey()).is_ok());
    }

    #[test]
    fn statistics_measure_each_channel() {
        // Two pixels of two channels, as one channel each of RGBA's would be: (1, 10, 0, 0)
        // and (3, 30, 0, 4).
        let rgba = image(2, 1, Channels::Four, vec![1u16, 10, 0, 0, 3, 30, 0, 4]);
        let out = run(&Statistics, json!({}), rgba).unwrap();
        let expected = json!({
            "pixels": 2,
            "mean": [2.0, 20.0, 0.0, 2.0],
            "std": [1.0, 10.0, 0.0, 2.0],
            "min": [1.0, 10.0, 0.0, 0.0],
            "max": [3.0, 30.0, 0.0, 4.0],
        });
        assert_eq!(serde_json::Value::Object(table(&out).clone()), expected);
        let flat = image(3, 1, Channels::One, vec![0.5f32; 3]);
        let out = run(&Statistics, json!({}), flat).unwrap();
        assert_eq!(
            (&table(&out)["std"], &table(&out)["mean"]),
            (&json!([0.0]), &json!([0.5]))
        );
        let bytes = image(1, 1, Channels::One, vec![200u8]);
        let out = run(&Statistics, json!({}), bytes).unwrap();
        let t = table(&out);
        assert_eq!(
            (&t["min"], &t["max"], &t["pixels"]),
            (&json!([200.0]), &json!([200.0]), &json!(1))
        );
        // Several rows, each padded: 2 × 3 pixels of 0 to 5.
        let tall = Image::with_stride(2, 3, Channels::One, 3, vec![0u16, 1, 9, 2, 3, 9, 4, 5])
            .unwrap()
            .into();
        let out = run(&Statistics, json!({}), tall).unwrap();
        assert_eq!(
            (&table(&out)["pixels"], &table(&out)["mean"]),
            (&json!(6), &json!([2.5]))
        );
        // A sample that isn't a number leaves its channel's mean unknown, its range not.
        let nan = image(2, 1, Channels::One, vec![f32::NAN, 1.0]);
        let out = run(&Statistics, json!({}), nan).unwrap();
        let t = table(&out);
        assert_eq!((&t["mean"], &t["std"]), (&json!([null]), &json!([null])));
        assert_eq!((&t["min"], &t["max"]), (&json!([1.0]), &json!([1.0])));
        let refused = run(
            &Statistics,
            json!({"bins": 4}),
            image(1, 1, Channels::One, vec![0u8]),
        );
        assert!(
            refused
                .unwrap_err()
                .to_string()
                .contains("unknown field `bins`")
        );
    }

    #[derive(Debug)]
    struct Elsewhere;

    impl DeviceBuffer for Elsewhere {
        fn device(&self) -> &str {
            "elsewhere:0"
        }

        fn bytes(&self) -> usize {
            1
        }
    }

    #[test]
    fn a_node_given_the_wrong_value_says_so() {
        let mut crop = (Crop.prepare(&json!({"x": 0, "y": 0, "width": 1, "height": 1}))).unwrap();
        let said = |step: &mut Box<dyn Step>, v: &Value| {
            step.run(&Context::cpu(), &[v]).unwrap_err().to_string()
        };
        assert_eq!(
            said(&mut crop, &Value::Scalar(1.0)),
            "crop was given a scalar"
        );
        let mut stats = Statistics.prepare(&json!({})).unwrap();
        assert_eq!(
            said(&mut stats, &Value::Table(Table::new())),
            "statistics was given a table"
        );
        let raster = Image::filled(1, 1, Channels::One, 0u8).unwrap().raster();
        let on_gpu = DeviceValue::new(raster, 1, Arc::new(Elsewhere))
            .unwrap()
            .into();
        assert_eq!(
            said(&mut stats, &on_gpu),
            format!(
                "statistics was given {}, on a GPU",
                PortType::image(Channels::One, SampleType::U8)
            )
        );
    }
}
