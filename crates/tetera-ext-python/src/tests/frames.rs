//! A run's values as messages: inputs lent in the ring's regions, memory given for outputs as
//! the worker asks, and outputs refused unless they are in the memory given for them.

use crate::channel::Message;
use crate::frames::{self, Outputs};
use serde_json::{Map, Value as Json, json};
use tetera_core::ErrorKind;
use tetera_core::frame::BayerPattern;
use tetera_node_api::{
    Channels, Descriptor, Encoded, Encoding, Image, Mask, Mosaic, PortSpec, PortType, Raster,
    SampleType, Value, Version,
};
use tetera_shm::Ring;

/// A question of the worker's: `kind`, with `fields`.
fn question(kind: &str, fields: Json) -> Message {
    let Json::Object(fields) = fields else {
        panic!("{fields} isn't an object");
    };
    Message {
        id: 1,
        kind: kind.to_owned(),
        fields,
    }
}

#[test]
fn a_rasters_rows_are_lent_side_by_side_in_a_region_the_message_names_whole() {
    let ring = Ring::new(8).unwrap();
    // Rows of 5 RGB pixels, 17 bytes apart: their 2 bytes of padding aren't lent.
    let samples: Vec<u8> = (0..51).collect();
    let image = Image::with_stride(5, 3, Channels::Three, 17, samples).unwrap();
    let words = Image::new(2, 1, Channels::One, vec![1_u16, 65535]).unwrap();
    let mosaic = Mosaic::new(BayerPattern::Bggr, 10, words.clone()).unwrap();
    let mask = Mask::new(Image::new(2, 1, Channels::One, vec![0_u8, 255]).unwrap()).unwrap();
    let inputs = [
        Value::from(image.clone()),
        Value::Raw(mosaic.clone()),
        Value::Mask(mask.clone()),
    ];
    let (sent, lent) = frames::lend(&ring, &inputs.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(lent.len(), 3);
    for ((message, region), raster) in
        sent.iter()
            .zip(&lent)
            .zip([image.raster(), mosaic.raster(), mask.raster()])
    {
        assert_eq!(
            message,
            &json!({
                "kind": "raster",
                "raster": raster,
                "mapping": { "name": region.name(), "length": region.capacity() },
                "offset": 0,
                "pitch": raster.row_bytes(),
            })
        );
        assert!(region.capacity() >= raster.row_bytes() * raster.height as usize);
    }
    let mut read = vec![0_u8; 45];
    lent[0].read(0, &mut read).unwrap();
    let rows: Vec<u8> = image.rows().flatten().copied().collect();
    assert_eq!(read, rows);
    let mut sites = [0_u16; 2];
    lent[1].read(0, &mut sites).unwrap();
    assert_eq!(sites, [1, 65535]);
    let mut inside = [9_u8; 2];
    lent[2].read(0, &mut inside).unwrap();
    assert_eq!(inside, [0, 255]);
}

#[test]
fn scalars_and_tables_go_in_the_message_and_numbers_json_hasnt_as_text() {
    let ring = Ring::new(1).unwrap();
    let table: Map<String, Json> = serde_json::from_value(json!({ "a": [1, null] })).unwrap();
    let inputs = [
        Value::Scalar(2.5),
        Value::Scalar(f64::NAN),
        Value::Scalar(f64::INFINITY),
        Value::Scalar(f64::NEG_INFINITY),
        Value::Table(table),
    ];
    let (sent, lent) = frames::lend(&ring, &inputs.iter().collect::<Vec<_>>()).unwrap();
    assert!(lent.is_empty());
    assert_eq!(
        sent,
        [
            json!({ "kind": "scalar", "value": 2.5 }),
            json!({ "kind": "scalar", "value": "nan" }),
            json!({ "kind": "scalar", "value": "inf" }),
            json!({ "kind": "scalar", "value": "-inf" }),
            json!({ "kind": "table", "value": { "a": [1, null] } }),
        ]
    );
    for (said, number) in [
        (json!(1), Some(1.0)),
        (json!(-0.5), Some(-0.5)),
        (json!("inf"), Some(f64::INFINITY)),
        (json!("-inf"), Some(f64::NEG_INFINITY)),
        (json!("Infinity"), None),
        (json!(null), None),
        (json!([1]), None),
    ] {
        assert_eq!(frames::scalar(Some(&said)), number, "{said}");
    }
    assert!(frames::scalar(Some(&json!("nan"))).unwrap().is_nan());
    assert_eq!(frames::scalar(None), None);
}

#[test]
fn an_input_a_python_node_cant_take_and_one_past_the_ring_are_refused() {
    let ring = Ring::new(2).unwrap();
    let encoded = Value::Encoded(Encoded::new(Encoding::Jpeg, vec![0xff, 0xd8]));
    let e = frames::lend(&ring, &[&Value::Scalar(1.0), &encoded]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        "input 1 is a JPEG image, which a Python node can't take"
    );
    let image = Value::from(Image::new(1, 1, Channels::One, vec![7_u8]).unwrap());
    let e = frames::lend(&ring, &[&image, &image, &image]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Busy);
    assert_eq!(
        e.message(),
        "input 2 can't be lent: a run takes and gives at most as many frames as its worker's \
         ring holds, and all 2 regions of the ring are held"
    );
    // What was lent is let go with the error.
    assert_eq!(ring.stats().held, 0);
}

/// An image of bytes, of `channels` or any.
fn image(channels: Option<Channels>) -> PortType {
    PortType::Image {
        channels,
        sample: Some(SampleType::U8),
    }
}

/// A node with an image of bytes out, `image`, and a scalar, `number`.
fn node() -> Descriptor {
    Descriptor::new("fixture.both", Version::new(1, 0, 0), "Both.")
        .output(PortSpec::new("image", image(None), "An image."))
        .output(PortSpec::new("number", PortType::Scalar, "A number."))
}

/// The raster of an image of `channels` of `sample`, `width` × `height`.
fn raster(channels: u8, sample: &str, width: u32, height: u32) -> Json {
    json!({
        "kind": { "kind": "image", "channels": channels, "sample": sample },
        "width": width,
        "height": height,
    })
}

#[test]
fn an_outputs_memory_is_given_once_for_a_raster_of_its_type() {
    let ring = Ring::new(8).unwrap();
    let node = node();
    let expected = [image(Some(Channels::Three)), PortType::Scalar];
    let mut outputs = Outputs::new(&ring, &node, &expected);
    let refused = |outputs: &mut Outputs<'_>, asked: Message| {
        let e = outputs.answer(&asked).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        e.message().to_owned()
    };
    let about = "node `fixture.both`'s output `image`";
    assert_eq!(
        refused(&mut outputs, question("ping", json!({}))),
        "the host answers no `ping` during a run"
    );
    for index in [json!(2), json!(-1), json!("0"), json!(null)] {
        let asked = question(
            "output",
            json!({ "index": index, "raster": raster(3, "u8", 2, 2) }),
        );
        assert_eq!(
            refused(&mut outputs, asked),
            format!("node `fixture.both` has 2 outputs, and no output {index}")
        );
    }
    for (said, why) in [
        (
            json!({ "width": 2 }),
            "what it asks memory for isn't a raster: ",
        ),
        (raster(3, "u8", 0, 2), "a raster has pixels, not 0 × 2"),
        (
            json!({ "kind": { "kind": "raw", "pattern": "RGGB", "significant_bits": 9,
                              "sample": "u8" }, "width": 2, "height": 2 }),
            "a mosaic of 8-bit sites has 1 to 8 significant bits, not 9",
        ),
        (
            json!({ "kind": { "kind": "raw", "pattern": "RGGB", "significant_bits": 8,
                              "sample": "f32" }, "width": 2, "height": 2 }),
            "a mosaic's sites are u8 or u16, not f32",
        ),
        (
            raster(4, "f32", 65536, 65536),
            "a frame of 65536 × 65536 is larger than 4 GiB",
        ),
    ] {
        let asked = question("output", json!({ "index": 0, "raster": said }));
        let message = refused(&mut outputs, asked);
        assert!(message.starts_with(&format!("{about}: {why}")), "{message}");
    }
    // Of another type than the output's, as its input made it.
    let asked = question(
        "output",
        json!({ "index": 0, "raster": raster(1, "u8", 2, 2) }),
    );
    let given = image(Some(Channels::One));
    assert_eq!(
        refused(&mut outputs, asked),
        format!("{about} is {}, not {given}", expected[0])
    );
    let asked = question(
        "output",
        json!({ "index": 1, "raster": raster(3, "u8", 2, 2) }),
    );
    assert_eq!(
        refused(&mut outputs, asked),
        format!(
            "node `fixture.both`'s output `number` is a scalar, not {}",
            expected[0]
        )
    );
    // Given, as a mapping's name and whole length, from its start, rows side by side.
    let asked = question(
        "output",
        json!({ "index": 0, "raster": raster(3, "u8", 2, 2) }),
    );
    let answer = outputs.answer(&asked).unwrap();
    let mapping = &answer["mapping"];
    assert!(
        mapping["name"]
            .as_str()
            .unwrap()
            .starts_with("Local\\tetera-"),
        "{answer}"
    );
    assert!(mapping["length"].as_u64().unwrap() >= 12);
    assert_eq!(
        (&answer["offset"], &answer["pitch"]),
        (&json!(0), &json!(6))
    );
    assert_eq!(
        refused(&mut outputs, asked),
        format!("{about} was given its memory already")
    );
    assert_eq!(ring.stats().held, 1);
}

/// An output the worker gives, in the memory `answer` gave, for an image of 3 channels of
/// bytes, 2 × 2.
fn in_memory(answer: &Json) -> Json {
    json!({
        "kind": "raster",
        "raster": raster(3, "u8", 2, 2),
        "mapping": answer["mapping"],
        "offset": 0,
        "pitch": 6,
    })
}

#[test]
fn outputs_are_taken_only_from_the_memory_given_for_them() {
    let ring = Ring::new(8).unwrap();
    let node = node();
    let expected = [image(Some(Channels::Three)), PortType::Scalar];
    let ask = |outputs: &mut Outputs<'_>| {
        let asked = question(
            "output",
            json!({ "index": 0, "raster": raster(3, "u8", 2, 2) }),
        );
        outputs.answer(&asked).unwrap()
    };
    let taken = |given: bool, answer: &dyn Fn(&Json) -> Json| {
        let mut outputs = Outputs::new(&ring, &node, &expected);
        let memory = if given { ask(&mut outputs) } else { json!({}) };
        outputs.take(&answer(&memory))
    };
    let about = "node `fixture.both`'s output `image`";
    let wrong = |given: bool, answer: &dyn Fn(&Json) -> Json| {
        let e = taken(given, answer).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Internal, "{e}");
        e.message().to_owned()
    };
    let scalar = json!({ "kind": "scalar", "value": 2 });
    let both = |image: Json, number: Json| json!({ "outputs": [image, number] });
    assert_eq!(
        wrong(true, &|_| json!({ "outputs": {} })),
        "the worker's answer for node `fixture.both` has no list of outputs"
    );
    assert_eq!(
        wrong(true, &|memory| json!({ "outputs": [in_memory(memory)] })),
        "node `fixture.both` gave 1 outputs, not 2"
    );
    assert_eq!(
        wrong(false, &|_| both(
            in_memory(&json!({ "mapping": {} })),
            scalar.clone()
        )),
        format!("{about} is in memory it never asked for")
    );
    for change in [
        ("raster", raster(3, "u8", 1, 4)),
        (
            "mapping",
            json!({ "name": "Local\\tetera-0-0", "length": 64 }),
        ),
        ("offset", json!(6)),
        ("pitch", json!(8)),
    ] {
        let elsewhere = |memory: &Json| {
            let mut output = in_memory(memory);
            output[change.0] = change.1.clone();
            both(output, scalar.clone())
        };
        let why = match change.0 {
            "raster" => "isn't the raster its memory was given for",
            _ => "isn't in the memory the host gave for it",
        };
        assert_eq!(
            wrong(true, &elsewhere),
            format!("{about} {why}"),
            "{}",
            change.0
        );
    }
    assert_eq!(
        wrong(true, &|memory| both(
            json!({ "kind": "scalar", "value": 1 }),
            in_memory(memory)
        )),
        format!(
            "{about} was given memory for {}, and is a scalar",
            expected[0]
        )
    );
    assert_eq!(
        wrong(true, &|memory| both(
            in_memory(memory),
            json!({ "kind": "scalar", "value": "x" })
        )),
        "node `fixture.both`'s output `number` is a scalar of no number"
    );
    assert_eq!(
        wrong(true, &|memory| both(
            in_memory(memory),
            json!({ "kind": "table", "value": [] })
        )),
        "node `fixture.both`'s output `number` is a table that isn't an object"
    );
    assert_eq!(
        wrong(true, &|memory| both(
            in_memory(memory),
            json!({ "kind": "pixels" })
        )),
        "node `fixture.both`'s output `number` is of a kind there is none of, `pixels`"
    );
    // In the memory given: read back, as a value of the host's own.
    let values = taken(true, &|memory| both(in_memory(memory), scalar.clone())).unwrap();
    let black = Image::new(2, 2, Channels::Three, vec![0_u8; 12]).unwrap();
    assert_eq!(values, [Value::from(black), Value::Scalar(2.0)]);
    assert_eq!(ring.stats().held, 0);
    let raster: Raster = serde_json::from_value(raster(3, "u8", 2, 2)).unwrap();
    assert_eq!(raster.row_bytes(), 6);
}
