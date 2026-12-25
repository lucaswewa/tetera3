//! A node's values both ways across ABI 1: every value the pipeline has on the host, lent by
//! its address and read back through checked views; outputs asked at their sizes, made by
//! the host, filled, and kept as its own; and each check broken on purpose.
//!
//! Ported from Tetera's `tetera-ext-sdk/src/tests.rs`, its tests of the values' views and
//! the host's buffers, here with the pipeline's values.

use crate::abi::{self, Kind, Str, Value as Lent};
use crate::values::{Made, Output, Read, ask, fill, lend, make, output, read, take};
use crate::{MAX_OUTPUT, MAX_OUTPUTS};
use serde_json::json;
use std::sync::Arc;
use tetera_core::frame::BayerPattern;
use tetera_node_api::{
    AnyImage, Channels, DeviceBuffer, DeviceValue, Encoded, Encoding, Image, Mask, Mosaic, Sites,
    Table, Value,
};

/// `lent`, a scalar or a table, taken back.
#[allow(unsafe_code)]
fn taken(lent: &Lent) -> Result<Value, String> {
    // SAFETY: each test's text outlives the read.
    unsafe { take(lent) }
}

/// `lent`, read as the glue reads an input.
#[allow(unsafe_code)]
fn read_back(lent: &Lent) -> Result<Read, String> {
    // SAFETY: each test lends a value it holds, or one whose bytes it holds, for the read;
    // or one the checks refuse before anything is read.
    unsafe { read(lent) }
}

/// A mosaic of `bits`-bit sites of `pattern`, `width × height`, of 16-bit words.
fn raw16(pattern: BayerPattern, bits: u8, width: u32, height: u32) -> Value {
    let most = (1_u32 << bits) - 1;
    let sites = (0..width * height).map(|i| (i * 37 % (most + 1)) as u16);
    let image = Image::new(width, height, Channels::One, sites.collect()).unwrap();
    Value::Raw(Mosaic::new(pattern, bits, image).unwrap())
}

/// A mosaic of 8-bit sites.
fn raw8(pattern: BayerPattern, bits: u8) -> Value {
    let most = (1_u32 << bits) - 1;
    let sites = (0..12_u32).map(|i| (i * 7 % (most + 1)) as u8).collect();
    let image = Image::new(4, 3, Channels::One, sites).unwrap();
    Value::Raw(Mosaic::new(pattern, bits, image).unwrap())
}

/// One of every value the pipeline has on the host: each kind, each pattern and each count
/// of channels, packed and padded.
fn every_value() -> Vec<Value> {
    let mut every = Vec::new();
    for pattern in [
        BayerPattern::Rggb,
        BayerPattern::Grbg,
        BayerPattern::Gbrg,
        BayerPattern::Bggr,
    ] {
        every.push(raw16(pattern, 12, 4, 2));
        every.push(raw8(pattern, 8));
    }
    every.push(raw16(BayerPattern::Rggb, 16, 3, 3));
    every.push(raw8(BayerPattern::Bggr, 1));
    for channels in [Channels::One, Channels::Three, Channels::Four] {
        let n = 3 * 2 * channels.count();
        let u8s: Vec<u8> = (0..n).map(|i| (i * 11) as u8).collect();
        let u16s: Vec<u16> = (0..n).map(|i| (i * 2_000) as u16).collect();
        let f32s: Vec<f32> = (0..n).map(|i| i as f32 * 0.25 - 1.0).collect();
        every.push(Image::new(3, 2, channels, u8s).unwrap().into());
        every.push(Image::new(3, 2, channels, u16s).unwrap().into());
        every.push(Image::new(3, 2, channels, f32s).unwrap().into());
    }
    // Rows padded, the last one's padding left off.
    let padded: Vec<u16> = vec![1, 2, 0, 0, 3, 4, 0, 0, 5, 6];
    every.push(
        Image::with_stride(2, 3, Channels::One, 4, padded)
            .unwrap()
            .into(),
    );
    let padded: Vec<f32> = vec![1.0, 2.0, 3.0, -1.0, 4.0, 5.0, 6.0, -1.0];
    every.push(
        Image::with_stride(1, 2, Channels::Three, 4, padded)
            .unwrap()
            .into(),
    );
    every.push(Value::Mask(Mask::from_fn(3, 3, |x, y| x == y).unwrap()));
    every.push(Value::Scalar(-2.5));
    let table: Table = serde_json::from_value(json!({ "b": 2, "a": "Größe" })).unwrap();
    every.push(Value::Table(table));
    every.push(Value::Table(Table::new()));
    every.push(Encoded::new(Encoding::Jpeg, vec![0xff, 0xd8, 0x00, 0xff, 0xd9]).into());
    every.push(Encoded::new(Encoding::Jpeg, Vec::new()).into());
    every
}

/// Where `value`'s samples or bytes are, if it has any.
fn samples_of(value: &Value) -> Option<*const u8> {
    match value {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => Some(sites.samples().as_ptr()),
            Sites::U16(sites) => Some(sites.samples().as_ptr().cast()),
        },
        Value::Image(AnyImage::U8(image)) => Some(image.samples().as_ptr()),
        Value::Image(AnyImage::U16(image)) => Some(image.samples().as_ptr().cast()),
        Value::Image(AnyImage::F32(image)) => Some(image.samples().as_ptr().cast()),
        Value::Mask(mask) => Some(mask.image().samples().as_ptr()),
        Value::Encoded(encoded) => Some(encoded.bytes().as_ptr()),
        _ => None,
    }
}

#[test]
fn every_value_on_the_host_is_lent_where_it_is_and_read_back_as_a_copy() {
    let mut texts = Vec::new();
    for value in every_value() {
        let lent = lend(&value, &mut texts).unwrap();
        if let Some(at) = samples_of(&value) {
            assert_eq!(lent.data.cast_const(), at, "lent without a copy: {value:?}");
        }
        let read = read_back(&lent).unwrap();
        assert_eq!(read.value, value, "read back as it was");
        if let (Some(lent_at), Some(copy_at)) = (samples_of(&value), samples_of(&read.value)) {
            let empty = matches!(&value, Value::Encoded(e) if e.bytes().is_empty());
            assert!(
                empty || lent_at != copy_at,
                "a copy, the library's: {value:?}"
            );
        }
    }
    // A table's text is kept for the call, each where it was lent.
    assert_eq!(texts, [r#"{"b":2,"a":"Größe"}"#, "{}"]);
}

#[test]
fn a_lent_values_layout_is_as_its_kind_says() {
    let mut texts = Vec::new();
    let lent = |value: &Value, texts: &mut Vec<String>| lend(value, texts).unwrap();
    let raw = lent(&raw16(BayerPattern::Gbrg, 12, 4, 2), &mut texts);
    assert_eq!(
        (
            raw.kind,
            raw.channels,
            raw.width,
            raw.height,
            raw.stride,
            raw.len
        ),
        (Kind::RAW_U16, 1, 4, 2, 8, 16)
    );
    assert_eq!((raw.bayer, raw.bits), (abi::bayer::GBRG, 12));
    let raw = lent(&raw8(BayerPattern::Grbg, 7), &mut texts);
    assert_eq!(
        (raw.kind, raw.stride, raw.bayer, raw.bits),
        (Kind::RAW_U8, 4, 2, 7)
    );
    let rgb = Image::new(2, 1, Channels::Three, vec![0.0_f32; 6]).unwrap();
    let rgb = lent(&rgb.into(), &mut texts);
    assert_eq!(
        (rgb.kind, rgb.channels, rgb.stride, rgb.len),
        (Kind::IMAGE_F32, 3, 24, 24)
    );
    let padded = Image::with_stride(2, 2, Channels::One, 3, vec![1_u16, 2, 0, 3, 4]).unwrap();
    let padded = lent(&padded.into(), &mut texts);
    assert_eq!(
        (padded.stride, padded.len),
        (6, 10),
        "its stride in bytes, its padding lent"
    );
    let mask = lent(
        &Value::Mask(Mask::from_fn(2, 2, |_, _| true).unwrap()),
        &mut texts,
    );
    assert_eq!((mask.kind, mask.channels, mask.len), (Kind::MASK, 1, 4));
    let jpeg = lent(
        &Encoded::new(Encoding::Jpeg, vec![1, 2, 3]).into(),
        &mut texts,
    );
    assert_eq!(
        (jpeg.kind, jpeg.len, jpeg.width, jpeg.stride),
        (Kind::JPEG, 3, 0, 0)
    );
    let scalar = lent(&Value::Scalar(2.5), &mut texts);
    assert_eq!((scalar.kind, scalar.scalar), (Kind::SCALAR, 2.5));
    assert!(
        scalar.data.is_null() && texts.is_empty(),
        "a scalar has no buffer, and no text"
    );
}

/// A GPU's buffer, as a test has one.
#[derive(Debug)]
struct OnGpu(usize);

impl DeviceBuffer for OnGpu {
    fn device(&self) -> &str {
        "test:0"
    }

    fn bytes(&self) -> usize {
        self.0
    }
}

#[test]
fn a_value_on_a_gpu_isnt_lent() {
    let image = Image::new(4, 2, Channels::One, vec![0_u8; 8]).unwrap();
    let on_gpu = DeviceValue::new(image.raster(), 4, Arc::new(OnGpu(8))).unwrap();
    assert_eq!(
        lend(&Value::from(on_gpu), &mut Vec::new()).unwrap_err(),
        "it is on a GPU, and ABI 1 carries values on the host"
    );
}

/// A value of `kind` lent at `data`: a 2 × 2 image of one channel, 2 bytes a sample, its
/// rows packed, unless a test says otherwise.
fn crafted(kind: Kind, data: *const u8) -> Lent {
    Lent {
        kind,
        channels: 1,
        width: 2,
        height: 2,
        stride: 4,
        bits: 12,
        data: data.cast_mut(),
        len: 8,
        ..Lent::NONE
    }
}

#[test]
fn a_lent_value_the_glue_cant_read_is_refused_unread() {
    // Aligned for any sample, and as long as any value below says it is.
    let buffer = [0_u64; 4];
    let at = buffer.as_ptr().cast::<u8>();
    let u16s = crafted(Kind::IMAGE_U16, at);
    assert!(read_back(&u16s).is_ok(), "the value the cases below break");
    let cases = [
        (
            Lent {
                kind: Kind(99),
                ..u16s
            },
            "its kind is 99, which ABI 1 doesn't have",
        ),
        (
            Lent {
                kind: Kind::NONE,
                ..u16s
            },
            "its kind is 0, which ABI 1 doesn't have",
        ),
        (
            Lent {
                channels: 2,
                ..u16s
            },
            "it has 2 channels",
        ),
        (
            Lent {
                kind: Kind::MASK,
                channels: 3,
                stride: 6,
                ..u16s
            },
            "it has 3 channels",
        ),
        (
            Lent {
                kind: Kind::RAW_U16,
                channels: 3,
                ..u16s
            },
            "it has 3 channels",
        ),
        (
            Lent {
                kind: Kind::RAW_U16,
                bayer: 4,
                ..u16s
            },
            "its tile is 4, which ABI 1 has no tile for",
        ),
        (
            Lent {
                kind: Kind::RAW_U16,
                bits: 17,
                ..u16s
            },
            "its 16-bit sites have 17 significant bits",
        ),
        (
            Lent {
                kind: Kind::RAW_U8,
                bits: 9,
                stride: 2,
                len: 4,
                ..u16s
            },
            "its 8-bit sites have 9 significant bits",
        ),
        (
            Lent {
                kind: Kind::RAW_U8,
                bits: 0,
                stride: 2,
                len: 4,
                ..u16s
            },
            "its 8-bit sites have 0 significant bits",
        ),
        (Lent { width: 0, ..u16s }, "it is 0 × 2"),
        (Lent { height: 0, ..u16s }, "it is 2 × 0"),
        (
            Lent { stride: 3, ..u16s },
            "its stride, 3 bytes, isn't whole samples of a row of 4",
        ),
        (
            Lent {
                stride: 5,
                len: 9,
                ..u16s
            },
            "its stride, 5 bytes, isn't whole samples of a row of 4",
        ),
        (
            Lent { len: 7, ..u16s },
            "it holds 7 bytes, fewer than its 8",
        ),
        (
            Lent {
                len: usize::MAX,
                ..u16s
            },
            "it holds 18446744073709551615 bytes, more than memory can",
        ),
        (
            Lent {
                data: std::ptr::null_mut(),
                ..u16s
            },
            "its samples aren't where an image of its type can be",
        ),
        (
            Lent {
                data: at.wrapping_add(1).cast_mut(),
                ..u16s
            },
            "its samples aren't where an image of its type can be",
        ),
        (
            Lent {
                kind: Kind::IMAGE_F32,
                data: at.wrapping_add(2).cast_mut(),
                stride: 8,
                len: 16,
                ..u16s
            },
            "its samples aren't where an image of its type can be",
        ),
        (
            Lent {
                kind: Kind::JPEG,
                data: std::ptr::null_mut(),
                len: 3,
                ..Lent::NONE
            },
            "its bytes aren't where it says",
        ),
    ];
    for (lent, why) in cases {
        assert_eq!(read_back(&lent).unwrap_err(), why, "{lent:?}");
    }
    // A table whose text isn't one.
    let table = |text: &str| Lent {
        kind: Kind::TABLE,
        text: Str::of(text),
        ..Lent::NONE
    };
    let list = read_back(&table("[1, 2]")).unwrap_err();
    assert!(
        list.starts_with("its table isn't a JSON object: "),
        "{list}"
    );
    let latin1 = [0xe9_u8];
    let bad = Lent {
        kind: Kind::TABLE,
        text: Str {
            ptr: latin1.as_ptr(),
            len: 1,
        },
        ..Lent::NONE
    };
    assert_eq!(read_back(&bad).unwrap_err(), "its table isn't UTF-8");
    assert_eq!(
        taken(&crafted(Kind::IMAGE_U8, at)).unwrap_err(),
        "its kind is 2, which ABI 1 doesn't have"
    );
}

#[test]
fn a_lent_frame_is_read_in_its_layout_and_no_further() {
    // Two rows of two `u16`s, 6 bytes apart, and bytes after them that aren't the frame's.
    let buffer: [u16; 8] = [1, 2, 0xdead, 3, 4, 0xbeef, 0xffff, 0xffff];
    let lent = Lent {
        kind: Kind::IMAGE_U16,
        channels: 1,
        width: 2,
        height: 2,
        stride: 6,
        data: buffer.as_ptr().cast::<u8>().cast_mut(),
        len: 10,
        ..Lent::NONE
    };
    let Value::Image(AnyImage::U16(image)) = read_back(&lent).unwrap().value else {
        panic!("an image of u16 samples");
    };
    assert_eq!(image.rows().collect::<Vec<_>>(), [&[1, 2], &[3, 4]]);
    assert_eq!(image.stride(), 3, "its stride kept, in samples");
    assert_eq!(
        image.samples(),
        [1, 2, 0xdead, 3, 4],
        "nothing past its `len` read"
    );
}

#[test]
fn an_output_is_asked_at_its_sizes_and_made_by_the_host_zeroed() {
    let mut texts = Vec::new();
    for value in every_value() {
        let asked = ask(&value, &mut texts).unwrap();
        let lent = lend(&value, &mut texts).unwrap();
        assert!(asked.data.is_null(), "the host says where: {value:?}");
        let sizes = |v: &Lent| (v.kind, v.channels, v.width, v.height, v.bayer, v.bits);
        assert_eq!(sizes(&asked), sizes(&lent));
        if asked.kind == Kind::JPEG {
            assert_eq!(asked.len, lent.len, "a JPEG image asks for its bytes");
        } else {
            assert_eq!(
                (asked.stride, asked.len),
                (0, 0),
                "the host says its stride: {value:?}"
            );
        }
        let Output::Made(made) = made_for(&asked) else {
            assert!(matches!(asked.kind, Kind::SCALAR | Kind::TABLE));
            continue;
        };
        let given = made.lent();
        assert_eq!(sizes(&given), sizes(&asked));
        if given.kind != Kind::JPEG {
            let row = given.width as usize * given.channels as usize * sample_size(given.kind);
            assert_eq!(
                (given.stride, given.len),
                (row, row * given.height as usize),
                "packed"
            );
        }
        assert!(zeroes(&given), "zeroed: {value:?}");
        let filled = filled(made, &asked, &value);
        assert!(!filled.wrote_past(), "{value:?}");
        let finished = filled.finish().unwrap();
        assert_eq!(finished, value, "as the step gave it");
    }
}

/// What the host makes of `asked`, as its `output` makes it.
#[allow(unsafe_code)]
fn made_for(asked: &Lent) -> Output {
    // SAFETY: each test's text outlives the call.
    unsafe { output(asked) }.unwrap()
}

/// `made`, filled with `value` as the glue fills it, or why not.
#[allow(unsafe_code)]
fn fill_into(made: &Lent, asked: &Lent, value: &Value) -> Result<(), String> {
    // SAFETY: the host made the buffer for the test, which holds it, and fills it once; or
    // the glue refuses it before it writes.
    unsafe { fill(made, asked, value) }
}

/// The bytes of a sample of `kind`.
fn sample_size(kind: Kind) -> usize {
    match kind {
        Kind::IMAGE_F32 => 4,
        Kind::IMAGE_U16 | Kind::RAW_U16 => 2,
        _ => 1,
    }
}

/// Whether the buffer `made` lends is zero.
#[allow(unsafe_code)]
fn zeroes(made: &Lent) -> bool {
    if made.len == 0 {
        return true;
    }
    // SAFETY: the host made the buffer, `len` bytes, for the test, which holds it.
    let bytes = unsafe { std::slice::from_raw_parts(made.data, made.len) };
    bytes.iter().all(|&b| b == 0)
}

/// `made`, filled with `value` as the glue fills it.
fn filled(made: Made, asked: &Lent, value: &Value) -> Made {
    fill_into(&made.lent(), asked, value).unwrap();
    made
}

#[test]
fn an_outputs_samples_are_the_buffer_the_host_made() {
    let mut texts = Vec::new();
    for value in every_value() {
        let asked = ask(&value, &mut texts).unwrap();
        if matches!(asked.kind, Kind::SCALAR | Kind::TABLE | Kind::JPEG) {
            continue;
        }
        let made = make(&asked).unwrap();
        let at = made.lent().data.cast_const();
        let finished = filled(made, &asked, &value).finish().unwrap();
        assert_eq!(
            samples_of(&finished),
            Some(at),
            "the host's buffer, kept: {value:?}"
        );
    }
}

/// `made`'s byte `offset` from its start, written as a library writing past it would.
#[allow(unsafe_code)]
fn write_at(made: &Made, offset: usize, byte: u8) {
    // SAFETY: within the host's allocation, which a guard follows; the test holds the buffer.
    unsafe { made.lent().data.add(offset).write(byte) };
}

#[test]
fn a_write_past_an_output_is_found_in_its_guard() {
    for asked in [
        Lent {
            kind: Kind::IMAGE_U8,
            channels: 3,
            width: 5,
            height: 2,
            ..Lent::NONE
        },
        Lent {
            kind: Kind::IMAGE_U16,
            channels: 1,
            width: 3,
            height: 3,
            ..Lent::NONE
        },
        Lent {
            kind: Kind::IMAGE_F32,
            channels: 4,
            width: 2,
            height: 2,
            ..Lent::NONE
        },
        Lent {
            kind: Kind::RAW_U16,
            channels: 1,
            width: 4,
            height: 2,
            bits: 10,
            ..Lent::NONE
        },
        Lent {
            kind: Kind::JPEG,
            len: 5,
            ..Lent::NONE
        },
        Lent {
            kind: Kind::JPEG,
            ..Lent::NONE
        },
    ] {
        let made = make(&asked).unwrap();
        let len = made.lent().len;
        assert!(!made.wrote_past(), "{asked:?}");
        // Its own bytes, written: not past it.
        if len > 0 {
            write_at(&made, len - 1, 0xff);
            assert!(!made.wrote_past(), "{asked:?}");
        }
        // A byte past it, even the guard's own value at another place, is found.
        write_at(&made, len, 0);
        assert!(made.wrote_past(), "the first byte past it: {asked:?}");
        let made = make(&asked).unwrap();
        // The last byte of the guard: at least 64 bytes, a row's at most 64 KiB.
        write_at(&made, len + 63, 0x5a);
        assert!(made.wrote_past(), "a row's or 64 bytes past it: {asked:?}");
    }
    // A row too many is caught: the guard is a row long.
    let wide = Lent {
        kind: Kind::IMAGE_U8,
        channels: 1,
        width: 1000,
        height: 2,
        ..Lent::NONE
    };
    let made = make(&wide).unwrap();
    write_at(&made, made.lent().len + 999, 1);
    assert!(made.wrote_past());
}

#[test]
fn the_host_refuses_an_output_it_cant_make() {
    let image = Lent {
        kind: Kind::IMAGE_U8,
        channels: 1,
        width: 2,
        height: 2,
        ..Lent::NONE
    };
    let cases = [
        (
            Lent {
                kind: Kind(99),
                ..image
            },
            "its kind is 99, which ABI 1 doesn't have",
        ),
        (
            Lent {
                kind: Kind::NONE,
                ..image
            },
            "its kind is 0, which ABI 1 doesn't have",
        ),
        (
            Lent {
                channels: 2,
                ..image
            },
            "it has 2 channels",
        ),
        (
            Lent {
                kind: Kind::MASK,
                channels: 4,
                ..image
            },
            "it has 4 channels",
        ),
        (Lent { width: 0, ..image }, "it is 0 × 2"),
        (
            Lent {
                kind: Kind::RAW_U8,
                bayer: 9,
                bits: 8,
                ..image
            },
            "its tile is 9, which ABI 1 has no tile for",
        ),
        (
            Lent {
                kind: Kind::RAW_U16,
                bits: 0,
                ..image
            },
            "its 16-bit sites have 0 significant bits",
        ),
        (
            Lent {
                kind: Kind::IMAGE_F32,
                channels: 4,
                width: 65_536,
                height: 65_536,
                ..image
            },
            "65536 × 65536 × 4 is larger than 4294967296 bytes",
        ),
        (
            Lent {
                kind: Kind::IMAGE_U8,
                width: u32::MAX,
                height: u32::MAX,
                channels: 4,
                ..image
            },
            "4294967295 × 4294967295 × 4 is larger than 4294967296 bytes",
        ),
        (
            Lent {
                kind: Kind::JPEG,
                len: MAX_OUTPUT + 1,
                ..Lent::NONE
            },
            "4294967297 bytes is larger than 4294967296 bytes",
        ),
    ];
    for (asked, why) in cases {
        assert_eq!(make(&asked).unwrap_err(), why, "{asked:?}");
    }
    // The largest it makes is 4 GiB, which no test allocates: one byte less than it is
    // within, and checked to be.
    assert_eq!(MAX_OUTPUT, 4 << 30);
    assert_eq!(MAX_OUTPUTS, 64);
}

#[test]
fn the_glue_refuses_a_buffer_made_other_than_asked() {
    let value: Value = Image::new(2, 2, Channels::One, vec![1_u8, 2, 3, 4])
        .unwrap()
        .into();
    let asked = ask(&value, &mut Vec::new()).unwrap();
    for other in [
        Lent { width: 3, ..asked },
        Lent {
            channels: 3,
            ..asked
        },
        Lent {
            kind: Kind::MASK,
            ..asked
        },
    ] {
        let made = make(&other).unwrap();
        let refused = fill_into(&made.lent(), &asked, &value);
        assert_eq!(refused.unwrap_err(), "the host made it other than asked");
    }
    let jpeg: Value = Encoded::new(Encoding::Jpeg, vec![1, 2, 3]).into();
    let jpeg_asked = ask(&jpeg, &mut Vec::new()).unwrap();
    let made = make(&Lent {
        len: 2,
        ..jpeg_asked
    })
    .unwrap();
    let refused = fill_into(&made.lent(), &jpeg_asked, &jpeg);
    assert_eq!(refused.unwrap_err(), "the host made it other than asked");
    // As asked, but in a layout the glue can't write through: refused before a byte is
    // written.
    let made = make(&asked).unwrap();
    let narrow = Lent {
        stride: 1,
        ..made.lent()
    };
    let refused = fill_into(&narrow, &asked, &value);
    assert_eq!(
        refused.unwrap_err(),
        "its stride, 1 bytes, isn't whole samples of a row of 2"
    );
    assert!(zeroes(&made.lent()), "nothing written");
}

#[test]
fn a_value_the_step_keeps_is_found_once_the_glue_lets_go_of_its_own() {
    let mut texts = Vec::new();
    for value in every_value() {
        let lent = lend(&value, &mut texts).unwrap();
        let read = read_back(&lent).unwrap();
        assert!(!read.kept(), "let go of: {value:?}");
        let read = read_back(&lent).unwrap();
        let keeps = read.value.clone();
        let has_samples = samples_of(&value).is_some();
        assert_eq!(read.kept(), has_samples, "kept: {value:?}");
        drop(keeps);
    }
}

#[test]
fn a_frame_of_the_simulated_cameras_default_size_crosses_both_ways() {
    // 1,600 × 1,200, as `tetera-sim-camera` makes one by default: a mosaic, and its colour.
    let (width, height) = (1_600, 1_200);
    let mosaic = raw16(BayerPattern::Rggb, 12, width, height);
    let rgb: Value = Image::filled(width, height, Channels::Three, 128_u8)
        .unwrap()
        .into();
    let mut texts = Vec::new();
    for value in [mosaic, rgb] {
        let read = read_back(&lend(&value, &mut texts).unwrap()).unwrap();
        assert_eq!(read.value, value);
        let asked = ask(&read.value, &mut texts).unwrap();
        let made = filled(make(&asked).unwrap(), &asked, &read.value);
        assert!(!made.wrote_past());
        assert_eq!(made.finish().unwrap(), value);
        assert!(!read.kept());
    }
}
