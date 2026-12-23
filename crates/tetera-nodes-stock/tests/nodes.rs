//! The stock nodes on the CPU: each gives what `tetera-imaging` and `tetera-jpeg` give, and
//! says where its parameters are wrong. And on a GPU that isn't CUDA, through its CPU twin.

mod common;

use common::*;
use serde_json::json;
use std::sync::Arc;
use tetera_ext_api::core::frame::BayerPattern;
use tetera_imaging::{BinMode, Curve, Demosaic, DisplayTransform, Histograms, Levels, Resize};
use tetera_node_api::node::{pointer_of, run_once};
use tetera_node_api::{
    AnyImage, Channels, Context, Gpu, Image, Mosaic, Node, Sample, Sites, Value,
};
use tetera_nodes_stock::display::DisplayNode;
use tetera_nodes_stock::histogram::{HistogramNode, RawHistogramNode};
use tetera_nodes_stock::jpeg::JpegNode;
use tetera_nodes_stock::raw::{BinNode, DemosaicNode, SuperpixelNode};
use tetera_nodes_stock::resize::ResizeNode;

/// `node` run once on the CPU, its one output.
fn one(node: &dyn Node, params: serde_json::Value, input: &Value) -> Value {
    let mut out = run_once(node, &params, &Context::cpu(), &[input]).unwrap();
    assert_eq!(out.len(), 1);
    out.remove(0)
}

/// What `node` says of `params`: where they are wrong, and how.
fn refused(node: &dyn Node, params: serde_json::Value) -> (String, String) {
    let e = node.prepare(&params).err().expect("refused");
    (
        pointer_of(&e).unwrap_or("").to_owned(),
        e.message().to_owned(),
    )
}

/// A mosaic's sites `sites`, as `tetera-imaging` reads them.
fn imaging<'a, S: Sample + tetera_imaging::Integer>(
    mosaic: &Mosaic,
    sites: &'a Image<S>,
) -> tetera_imaging::MosaicRef<'a, S> {
    let layout = tetera_imaging::MosaicLayout {
        width: sites.width(),
        height: sites.height(),
        pattern: mosaic.pattern(),
        significant_bits: mosaic.significant_bits(),
    };
    tetera_imaging::MosaicRef::new(layout, sites.stride(), sites.samples()).unwrap()
}

/// An image as `tetera-imaging` reads it.
fn view<T: Sample + tetera_imaging::Sample>(image: &Image<T>) -> tetera_imaging::ImageRef<'_, T> {
    let channels = image.channels().count() as u8;
    let (w, h, stride) = (image.width(), image.height(), image.stride());
    tetera_imaging::ImageRef::new(w, h, channels, stride, image.samples()).unwrap()
}

/// The words of a mosaic's sites.
fn word_sites(mosaic: &Mosaic) -> &Image<u16> {
    match mosaic.sites() {
        Sites::U16(sites) => sites,
        Sites::U8(_) => panic!("words"),
    }
}

#[test]
fn the_stock_nodes_register_as_the_extension_each_checked_and_live() {
    let registrar = registrar();
    let registered: Vec<(&str, &str)> = (registrar.nodes().iter())
        .map(|(id, _, r)| (id, r.by.as_str()))
        .collect();
    let ids: Vec<&str> = registered.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids,
        [
            "tetera.bin",
            "tetera.demosaic",
            "tetera.display",
            "tetera.histogram",
            "tetera.jpeg",
            "tetera.raw_histogram",
            "tetera.resize",
            "tetera.superpixel",
        ],
        "and neither crop nor statistics, the pipeline's"
    );
    assert!(registered.iter().all(|(_, by)| *by == "tetera.nodes-stock"));
    for node in tetera_nodes_stock::nodes() {
        let d = node.descriptor();
        d.check().unwrap_or_else(|e| panic!("{}: {e}", d.id));
        assert!(
            d.live && !d.stateful,
            "{} runs live, on its inputs alone",
            d.id
        );
        assert_eq!(d.version.major, 1, "{}", d.id);
    }
}

#[test]
fn binning_gives_what_tetera_imaging_gives_and_by_1_gives_the_mosaic_itself() {
    let raw = mosaic(37, 29, BayerPattern::Grbg, 12);
    for (factor, mode, name) in [(2, BinMode::Mean, "mean"), (3, BinMode::Sum, "sum")] {
        let params = json!({"factor": factor, "mode": name});
        let Value::Raw(out) = one(&BinNode, params, &Value::Raw(raw.clone())) else {
            panic!("a mosaic");
        };
        let sites = word_sites(&raw);
        let expected = tetera_imaging::bin(imaging(&raw, sites), factor, mode).unwrap();
        assert_eq!(out.pattern(), BayerPattern::Grbg);
        assert_eq!(out.significant_bits(), expected.layout().significant_bits);
        let got = word_sites(&out);
        assert_eq!(
            (got.width(), got.height()),
            (expected.layout().width, expected.layout().height)
        );
        assert_eq!(
            got.samples(),
            expected.sites().samples(),
            "by {factor}, {name}"
        );
    }
    // By 1, the mosaic itself, not a copy.
    let Value::Raw(same) = one(&BinNode, json!({"factor": 1}), &Value::Raw(raw.clone())) else {
        panic!("a mosaic");
    };
    let at = |m: &Mosaic| word_sites(m).samples().as_ptr();
    assert_eq!(at(&same), at(&raw));
    // A sum of 4 × 4 sites of 16 bits needs 20.
    let full = Value::Raw(mosaic(16, 16, BayerPattern::Rggb, 16));
    let e = run_once(
        &BinNode,
        &json!({"factor": 4, "mode": "sum"}),
        &Context::cpu(),
        &[&full],
    );
    assert!(e.unwrap_err().message().contains("bin by the mean"));
}

#[test]
fn the_superpixel_and_demosaicing_give_what_tetera_imaging_gives() {
    let raw = mosaic(33, 18, BayerPattern::Gbrg, 12);
    let sites = word_sites(&raw);
    let Value::Image(AnyImage::U16(rgb)) =
        one(&SuperpixelNode, json!({}), &Value::Raw(raw.clone()))
    else {
        panic!("RGB in words");
    };
    let expected = tetera_imaging::superpixel(imaging(&raw, sites));
    assert_eq!(
        (rgb.width(), rgb.height(), rgb.channels()),
        (16, 9, Channels::Three)
    );
    assert_eq!(rgb.samples(), expected.samples());
    // Of bytes, widened to words.
    let raw8 = mosaic8(10, 8, BayerPattern::Bggr);
    let Value::Image(AnyImage::U16(rgb)) =
        one(&SuperpixelNode, json!({}), &Value::Raw(raw8.clone()))
    else {
        panic!("RGB in words");
    };
    let Sites::U8(sites8) = raw8.sites() else {
        panic!("bytes")
    };
    let expected = tetera_imaging::superpixel(imaging(&raw8, sites8));
    let widened: Vec<u16> = expected.samples().iter().map(|&v| v.into()).collect();
    assert_eq!(rgb.samples(), widened);
    for (method, name) in [
        (Demosaic::Bilinear, "bilinear"),
        (Demosaic::MalvarHeCutler, "malvar_he_cutler"),
    ] {
        let params = json!({"method": name});
        let Value::Image(AnyImage::U16(rgb)) = one(&DemosaicNode, params, &Value::Raw(raw.clone()))
        else {
            panic!("RGB in words");
        };
        let expected: tetera_imaging::Image<u16> =
            tetera_imaging::demosaic(imaging(&raw, sites), method).unwrap();
        assert_eq!((rgb.width(), rgb.height()), (33, 18));
        assert_eq!(rgb.samples(), expected.samples(), "{name}");
    }
    // Malvar, He and Cutler's when the recipe doesn't say.
    let default = one(&DemosaicNode, json!({}), &Value::Raw(raw.clone()));
    let mhc = one(
        &DemosaicNode,
        json!({"method": "malvar_he_cutler"}),
        &Value::Raw(raw),
    );
    assert_eq!(default, mhc);
    let small = Value::Raw(mosaic(2, 2, BayerPattern::Rggb, 12));
    let e = run_once(&DemosaicNode, &json!({}), &Context::cpu(), &[&small]).unwrap_err();
    assert!(e.message().contains("at least 3 × 3, not 2 × 2"), "{e}");
    let e = run_once(
        &SuperpixelNode,
        &json!({}),
        &Context::cpu(),
        &[&Value::Raw(mosaic(1, 4, BayerPattern::Rggb, 12))],
    );
    assert!(e.unwrap_err().message().contains("no whole tile"));
}

#[test]
fn resizing_gives_what_tetera_imaging_gives_and_to_its_size_the_image_itself() {
    let to = json!({"width": 23, "height": 17});
    let rgb = bytes(50, 40, Channels::Three);
    let Value::Image(AnyImage::U8(out)) = one(&ResizeNode, to.clone(), &rgb.clone().into()) else {
        panic!("bytes");
    };
    let plan = Resize::new(50, 40, 23, 17).unwrap();
    assert_eq!(
        out.samples(),
        tetera_imaging::resize(view(&rgb), &plan).unwrap().samples()
    );
    let grey = words(9, 7, Channels::One, 16);
    let Value::Image(AnyImage::U16(out)) = one(&ResizeNode, to, &grey.clone().into()) else {
        panic!("words");
    };
    let plan = Resize::new(9, 7, 23, 17).unwrap();
    assert_eq!(
        out.samples(),
        tetera_imaging::resize(view(&grey), &plan)
            .unwrap()
            .samples()
    );
    // To its own size, the image itself.
    let Value::Image(AnyImage::U16(same)) = one(
        &ResizeNode,
        json!({"width": 9, "height": 7}),
        &grey.clone().into(),
    ) else {
        panic!("words");
    };
    assert_eq!(same.samples().as_ptr(), grey.samples().as_ptr());
    // The step keeps its plan for the size it is given, and makes another for another.
    let mut step = ResizeNode
        .prepare(&json!({"width": 4, "height": 4}))
        .unwrap();
    for (w, h) in [(8, 8), (8, 8), (12, 6)] {
        let image: Value = bytes(w, h, Channels::One).into();
        let Value::Image(AnyImage::U8(out)) =
            step.run(&Context::cpu(), &[&image]).unwrap().remove(0)
        else {
            panic!("bytes");
        };
        assert_eq!((out.width(), out.height()), (4, 4));
    }
    let floats: Value = Image::filled(4, 4, Channels::One, 0.5f32).unwrap().into();
    let e = run_once(
        &ResizeNode,
        &json!({"width": 2, "height": 2}),
        &Context::cpu(),
        &[&floats],
    );
    assert!(e.unwrap_err().message().contains("not f32"));
}

#[test]
fn the_display_transform_gives_what_tetera_imaging_gives_by_channel() {
    let rgb = words(31, 17, Channels::Three, 12);
    let levels = [(0, 4095), (100, 3000), (16, 4000)];
    let params = json!({
        "levels": levels.map(|(black, white)| json!({"black": black, "white": white})),
        "curve": {"gamma": 2.2},
    });
    let Value::Image(AnyImage::U8(out)) = one(&DisplayNode, params, &rgb.clone().into()) else {
        panic!("bytes");
    };
    let levels = levels.map(|(black, white)| Levels { black, white });
    let transform = DisplayTransform::new(&levels, Curve::Gamma(2.2)).unwrap();
    let expected = tetera_imaging::display(view(&rgb), &transform).unwrap();
    assert_eq!(
        (out.width(), out.height(), out.channels()),
        (31, 17, Channels::Three)
    );
    assert_eq!(out.samples(), expected.samples());
    // One level for every channel, and sRGB's curve when the recipe doesn't say.
    let params = json!({"levels": [{"black": 0, "white": 4095}]});
    let Value::Image(AnyImage::U8(out)) = one(&DisplayNode, params.clone(), &rgb.clone().into())
    else {
        panic!("bytes");
    };
    let level = Levels {
        black: 0,
        white: 4095,
    };
    let transform = DisplayTransform::uniform(3, level, Curve::Srgb).unwrap();
    assert_eq!(
        out.samples(),
        tetera_imaging::display(view(&rgb), &transform)
            .unwrap()
            .samples()
    );
    // The same step, given grey: its one level serves.
    let mut step = DisplayNode.prepare(&params).unwrap();
    let grey: Value = bytes(5, 5, Channels::One).into();
    step.run(&Context::cpu(), &[&rgb.into()]).unwrap();
    let out = step.run(&Context::cpu(), &[&grey]).unwrap();
    assert_eq!(
        out[0].port_type().to_string(),
        "an image of 1 channel of u8"
    );
    // Two levels for three channels.
    let two = json!({"levels": [{"black": 0, "white": 9}, {"black": 0, "white": 9}]});
    let e = run_once(
        &DisplayNode,
        &two,
        &Context::cpu(),
        &[&words(4, 4, Channels::Three, 4).into()],
    );
    assert!(
        e.unwrap_err()
            .message()
            .contains("levels for 2 channels, and the image has 3")
    );
}

#[test]
fn histograms_give_what_tetera_imaging_counts() {
    let rgb = words(40, 30, Channels::Three, 12);
    let Value::Table(table) = one(
        &HistogramNode,
        json!({"bins": 64, "full_scale": 4095}),
        &rgb.clone().into(),
    ) else {
        panic!("a table");
    };
    let expected = Histograms::of_image(view(&rgb), 4095, 64).unwrap();
    assert_eq!(table["full_scale"], json!(4095));
    assert_eq!(table["bins"], json!(64));
    assert_eq!(table["counts"], json!(expected.all()));
    // To the full scale of the samples when the recipe doesn't say, in 256 bins.
    let Value::Table(table) = one(&HistogramNode, json!({}), &rgb.into()) else {
        panic!("a table");
    };
    assert_eq!(
        (table["full_scale"].clone(), table["bins"].clone()),
        (json!(65_535), json!(256))
    );
    let Value::Table(table) = one(
        &HistogramNode,
        json!({}),
        &bytes(8, 8, Channels::One).into(),
    ) else {
        panic!("a table");
    };
    assert_eq!(table["full_scale"], json!(255));
    let total: u64 = table["counts"][0]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_u64().unwrap())
        .sum();
    assert_eq!(total, 64, "every pixel counted once");
    // A mosaic's, of red, green and blue, to its full scale.
    let raw = mosaic(20, 14, BayerPattern::Rggb, 10);
    let Value::Table(table) = one(
        &RawHistogramNode,
        json!({"bins": 32}),
        &Value::Raw(raw.clone()),
    ) else {
        panic!("a table");
    };
    let expected = Histograms::of_mosaic(imaging(&raw, word_sites(&raw)), 32).unwrap();
    assert_eq!(table["full_scale"], json!(1023));
    assert_eq!(table["counts"], json!(expected.all()));
    assert_eq!(table["counts"].as_array().unwrap().len(), 3);
}

#[test]
fn jpeg_gives_what_tetera_jpeg_encodes_grey_or_rgb() {
    let rgb = bytes(64, 48, Channels::Three);
    let Value::Encoded(jpeg) = one(&JpegNode, json!({"quality": 90}), &rgb.clone().into()) else {
        panic!("a JPEG");
    };
    let pixels = tetera_jpeg::Pixels::rgb(rgb.samples(), 64, 48, rgb.stride()).unwrap();
    let options = tetera_jpeg::Options {
        quality: 90,
        ..tetera_jpeg::Options::default()
    };
    assert_eq!(jpeg.bytes(), tetera_jpeg::encode(pixels, options).unwrap());
    assert_eq!(jpeg_size(jpeg.bytes()), (64, 48));
    let grey = bytes(30, 20, Channels::One);
    let Value::Encoded(jpeg) = one(&JpegNode, json!({}), &grey.into()) else {
        panic!("a JPEG");
    };
    assert_eq!(jpeg_size(jpeg.bytes()), (30, 20));
    let rgba: Value = bytes(4, 4, Channels::Four).into();
    let e = run_once(&JpegNode, &json!({}), &Context::cpu(), &[&rgba]).unwrap_err();
    assert!(e.message().contains("grey or RGB, not 4 channels"), "{e}");
}

#[test]
fn wrong_parameters_are_refused_where_they_are_wrong() {
    let cases: [(&dyn Node, serde_json::Value, &str, &str); 11] = [
        (&BinNode, json!({"factor": 0}), "/factor", "1 to 4, not 0"),
        (&BinNode, json!({"factor": 5}), "/factor", "1 to 4, not 5"),
        (
            &ResizeNode,
            json!({"width": 0, "height": 5}),
            "/width",
            "at least 1 × 1",
        ),
        (
            &ResizeNode,
            json!({"width": 5, "height": 0}),
            "/height",
            "not 5 × 0",
        ),
        (
            &DisplayNode,
            json!({"levels": []}),
            "/levels",
            "1 to 4 channels, not 0",
        ),
        (
            &DisplayNode,
            json!({"levels": [{"black": 0, "white": 9}, {"black": 9, "white": 9}]}),
            "/levels/1/white",
            "white, 9, must be above black, 9",
        ),
        (
            &DisplayNode,
            json!({"levels": [{"black": 0, "white": 9}], "curve": {"gamma": 0.0}}),
            "/curve/gamma",
            "above 0, not 0",
        ),
        (
            &HistogramNode,
            json!({"bins": 0}),
            "/bins",
            "1 to 65536 bins, not 0",
        ),
        (
            &RawHistogramNode,
            json!({"bins": 70_000}),
            "/bins",
            "not 70000",
        ),
        (
            &JpegNode,
            json!({"quality": 0}),
            "/quality",
            "1 to 100, not 0",
        ),
        (
            &JpegNode,
            json!({"quality": 101}),
            "/quality",
            "1 to 100, not 101",
        ),
    ];
    for (node, params, pointer, message) in cases {
        let (at, said) = refused(node, params.clone());
        assert_eq!(at, pointer, "{params}: {said}");
        assert!(said.contains(message), "{params}: {said}");
    }
    // What serde refuses, as the node's parameters say.
    for (node, params) in [
        (&BinNode as &dyn Node, json!({"factor": 2, "mod": "sum"})),
        (&BinNode, json!({"mode": "sum"})),
        (&BinNode, json!({"factor": 2, "mode": "median"})),
        (&DemosaicNode, json!({"method": "nearest"})),
        (&SuperpixelNode, json!({"anything": 1})),
        (
            &DisplayNode,
            json!({"levels": [{"black": 0, "white": 9}], "curve": "log"}),
        ),
        (&JpegNode, json!({"subsampling": "4:1:1"})),
    ] {
        assert!(node.prepare(&params).is_err(), "{params}");
    }
}

#[test]
fn a_step_given_what_its_node_doesnt_take_says_which_node_and_what_it_was_given() {
    let rgb: Value = words(4, 4, Channels::Three, 12).into();
    let raw = Value::Raw(mosaic(4, 4, BayerPattern::Rggb, 12));
    let cases: [(&dyn Node, serde_json::Value, &Value); 3] = [
        (&SuperpixelNode, json!({}), &rgb),
        (&ResizeNode, json!({"width": 2, "height": 2}), &raw),
        (&JpegNode, json!({}), &rgb),
    ];
    for (node, params, input) in cases {
        let id = &node.descriptor().id;
        // The node's ports refuse it before its step runs...
        assert!(
            run_once(node, &params, &Context::cpu(), &[input]).is_err(),
            "{id}"
        );
        // ...so a step given it past them is a bug, and says so.
        let mut step = node.prepare(&params).unwrap();
        let e = step.run(&Context::cpu(), &[input]).unwrap_err();
        assert!(
            e.message().starts_with(&format!("{id} was given ")),
            "{id}: {e}"
        );
    }
}

#[test]
fn on_a_gpu_that_isnt_cuda_a_node_runs_its_cpu_twin_its_rasters_copied() {
    let gpu = Arc::new(HostGpu::default());
    let context = Context::on_gpu(gpu.as_ref());
    let raw = Value::Raw(mosaic(16, 12, BayerPattern::Rggb, 12));
    let on_gpu = Value::Device(gpu.upload(&raw).unwrap());
    let params = json!({});
    let out = run_once(&DemosaicNode, &params, &context, &[&on_gpu]).unwrap();
    let [Value::Device(out)] = &out[..] else {
        panic!("its output on the GPU, not {out:?}");
    };
    assert_eq!(
        gpu.copies(),
        (2, 1),
        "the input up and down, and the output up"
    );
    let expected = run_once(&DemosaicNode, &params, &Context::cpu(), &[&raw]).unwrap();
    assert_eq!(gpu.download(out).unwrap(), expected[0]);
    // The display transform too, its tables made on the host.
    let grey: Value = words(8, 8, Channels::One, 12).into();
    let on_gpu = Value::Device(gpu.upload(&grey).unwrap());
    let display = json!({"levels": [{"black": 0, "white": 4095}]});
    let shown = run_once(&DisplayNode, &display, &context, &[&on_gpu]).unwrap();
    let [Value::Device(shown)] = &shown[..] else {
        panic!("its output on the GPU, not {shown:?}");
    };
    let expected = run_once(&DisplayNode, &display, &Context::cpu(), &[&grey]).unwrap();
    assert_eq!(gpu.download(shown).unwrap(), expected[0]);
}

#[test]
fn the_preview_recipe_on_a_gpu_that_isnt_cuda_gives_what_it_gives_on_the_cpu() {
    let gpu = Arc::new(HostGpu::default());
    let engine = engine(Some(gpu.clone()));
    let recipe = tetera_nodes_stock::preview::default_recipe();
    let mut on_gpu = engine.plan(&recipe, live()).unwrap();
    let mut on_cpu = engine.plan(&recipe, live().on_cpu()).unwrap();
    use tetera_pipeline::Where::{Cpu, Gpu};
    assert_eq!(
        on_gpu.placement(),
        [
            ("bin", Gpu),
            ("rgb", Gpu),
            ("fit", Gpu),
            ("display", Gpu),
            ("jpeg", Cpu)
        ]
    );
    let frame = Value::Raw(mosaic(160, 120, BayerPattern::Rggb, 12));
    let gpu_run = on_gpu.run(inputs([("frame", frame.clone())])).unwrap();
    let cpu_run = on_cpu.run(inputs([("frame", frame)])).unwrap();
    assert_eq!(gpu_run.outputs, cpu_run.outputs);
    assert_eq!(jpeg_size(jpeg_of(&cpu_run.outputs)), (960, 720));
    let copies = gpu_run.report.copies;
    assert_eq!(
        (copies.uploads, copies.downloads),
        (1, 1),
        "up once, down once"
    );
}
