//! `samples.invert` run on its own, as `run_once` runs a node, its inputs and outputs held
//! to its descriptor: each kind of image, its maximum, what it takes, and its descriptor.

use super::*;
use proptest::prelude::*;
use tetera_ext_api::core::ErrorKind;
use tetera_ext_api::core::frame::BayerPattern;
use tetera_ext_api::node::node::{pointer_of, run_once};
use tetera_ext_api::node::{Backends, Channels, Mosaic, SampleType};
use tetera_ext_api::serde_json::json;

/// `inputs` inverted with `parameters`, on the CPU.
fn invert(parameters: serde_json::Value, inputs: &[&Value]) -> Result<Vec<Value>> {
    run_once(&InvertNode, &parameters, &Context::cpu(), inputs)
}

/// An image of `channels`, `width` pixels across, of `samples`.
fn image<T: Sample>(width: u32, channels: Channels, samples: Vec<T>) -> Value
where
    AnyImage: From<Image<T>>,
{
    let height = (samples.len() / (width as usize * channels.count())) as u32;
    Value::from(Image::new(width, height, channels, samples).unwrap())
}

#[test]
fn it_inverts_each_kind_of_image() {
    let u8s = image(2, Channels::Three, vec![0u8, 1, 2, 100, 254, 255]);
    let out = invert(json!({}), &[&u8s]).unwrap();
    let inverted = image(2, Channels::Three, vec![255u8, 254, 253, 155, 1, 0]);
    assert_eq!(out, [inverted]);

    // 12 bits in u16, and a sample above the maximum, which inverts to 0.
    let u16s = image(1, Channels::One, vec![0u16, 4_000, 4_095, 4_100]);
    let out = invert(json!({"maximum": 4_095}), &[&u16s]).unwrap();
    assert_eq!(out, [image(1, Channels::One, vec![4_095u16, 95, 0, 0])]);
    let full = invert(json!({}), &[&u16s]).unwrap();
    assert_eq!(
        full,
        [image(
            1,
            Channels::One,
            vec![65_535u16, 61_535, 61_440, 61_435]
        )]
    );

    let floats = image(1, Channels::Four, vec![0.0f32, 0.25, 1.0, 1.5]);
    let out = invert(json!({}), &[&floats]).unwrap();
    assert_eq!(
        out,
        [image(1, Channels::Four, vec![1.0f32, 0.75, 0.0, -0.5])]
    );
    let out = invert(json!({"maximum": 2.5}), &[&floats]).unwrap();
    assert_eq!(
        out,
        [image(1, Channels::Four, vec![2.5f32, 2.25, 1.5, 1.0])]
    );
}

#[test]
fn a_padded_images_padding_is_left_out() {
    // Two rows of two, four samples apart: the 99s are padding.
    let padded = Image::with_stride(2, 2, Channels::One, 4, vec![1u8, 2, 99, 99, 3, 4]).unwrap();
    let out = invert(json!({}), &[&Value::from(padded)]).unwrap();
    let [Value::Image(AnyImage::U8(inverted))] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(inverted.samples(), [254, 253, 252, 251]);
    assert_eq!(inverted.stride(), 2, "packed");
}

#[test]
fn its_maximum_fits_the_samples_type() {
    let u8s = image(1, Channels::One, vec![10u8]);
    let e = invert(json!({"maximum": 300}), &[&u8s]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        "samples.invert's maximum, 300, isn't a whole number up to 255, as its image's \
         samples are"
    );
    let e = invert(json!({"maximum": 7.5}), &[&u8s]).unwrap_err();
    assert!(e.message().contains("7.5, isn't a whole number"), "{e}");
    // A fraction is a maximum for floats.
    let floats = image(1, Channels::One, vec![1.0f32]);
    invert(json!({"maximum": 7.5}), &[&floats]).unwrap();

    // Refused as it is prepared, whatever it is given, saying where.
    for bad in [0.0, -1.0] {
        let e = InvertNode
            .prepare(&json!({ "maximum": bad }))
            .err()
            .unwrap();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(pointer_of(&e), Some("/maximum"));
        assert!(e.message().contains("a number above 0"), "{e}");
    }
    let e = InvertNode.prepare(&json!({"maxmum": 4_095})).err().unwrap();
    assert!(e.message().starts_with("unknown field `maxmum`"), "{e}");
    assert!(InvertNode.prepare(&json!({"maximum": null})).is_ok());
}

#[test]
fn it_takes_one_image_and_nothing_else() {
    let refused = |inputs: &[&Value]| invert(json!({}), inputs).unwrap_err().to_string();
    assert_eq!(refused(&[]), "node `samples.invert` takes 1 inputs, not 0");
    assert_eq!(
        refused(&[&Value::Scalar(1.0)]),
        "node `samples.invert`'s input `image` takes an image, not a scalar"
    );
    let sites = Image::new(2, 2, Channels::One, vec![0u16; 4]).unwrap();
    let mosaic = Value::from(Mosaic::new(BayerPattern::Rggb, 12, sites).unwrap());
    assert_eq!(
        refused(&[&mosaic]),
        "node `samples.invert`'s input `image` takes an image, not a raw mosaic"
    );
    // Its step, given what its descriptor keeps from it, says so as a bug.
    let mut step = InvertNode.prepare(&json!({})).unwrap();
    let e = step
        .run(&Context::cpu(), &[&Value::Scalar(1.0)])
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(e.message(), "samples.invert was given a scalar");
}

#[test]
fn its_descriptor_says_its_ports_and_where_it_runs() {
    let d = InvertNode.descriptor();
    d.check().unwrap();
    assert_eq!((d.id.as_ref(), &d.version), (ID, &Version::new(1, 0, 0)));
    assert_eq!(d.inputs[0].ty, PortType::ANY_IMAGE);
    assert_eq!(d.outputs[0].follows.as_deref(), Some("image"));
    let rgb16 = PortType::image(Channels::Three, SampleType::U16);
    assert_eq!(d.output_types(&[rgb16]), [rgb16]);
    // On the CPU alone, as the extension API runs no kernel of an extension's; live, as it
    // is quick; and keeping nothing from one frame to the next.
    assert_eq!(d.backends, Backends::Cpu);
    assert!(d.live && !d.stateful);
    assert_eq!(
        d.parameters["properties"]["maximum"]["type"],
        json!(["number", "null"])
    );
}

proptest! {
    #[test]
    fn inverted_twice_an_image_is_itself(
        width in 1u32..9,
        rows in 1u32..9,
        seed in any::<u64>(),
        maximum in 1u16..=u16::MAX,
    ) {
        let n = (width * rows) as usize * 3;
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (state >> 33) as u32
        };
        let bytes: Vec<u8> = (0..n).map(|_| next() as u8).collect();
        let u8s = image(width, Channels::Three, bytes);
        let once = invert(json!({}), &[&u8s]).unwrap();
        prop_assert_eq!(&invert(json!({}), &[&once[0]]).unwrap()[0], &u8s);

        // Samples up to the maximum come back; one above it would come back as the maximum,
        // so the samples are drawn up to it.
        let words: Vec<u16> = (0..n).map(|_| (next() % (u32::from(maximum) + 1)) as u16).collect();
        let u16s = image(width, Channels::Three, words);
        let given = json!({ "maximum": maximum });
        let once = invert(given.clone(), &[&u16s]).unwrap();
        prop_assert_eq!(&invert(given, &[&once[0]]).unwrap()[0], &u16s);
    }
}
