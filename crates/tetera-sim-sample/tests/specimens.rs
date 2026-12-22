//! The phase's promises (P1.02), through the crate's public face: the same seed gives the
//! same pixels; tiles meet without a seam; the ground truth matches what is drawn, every
//! nucleus inside a dark blob of its stain; and a specimen is held as `Arc<dyn Specimen>` and
//! drawn from any thread.

use std::sync::Arc;
use tetera_core::PointUm;
use tetera_sim_sample::{
    Area, BlobConfig, Depth, FINEST, Kind, Layout, Options, Patch, Picture, SlideImage, Specimen,
    SpecimenConfig, Surface, TILE, TissueConfig, Transmittance, View,
};

fn build(config: &SpecimenConfig) -> Arc<dyn Specimen> {
    config.build_with(&Options::cpu()).unwrap()
}

fn blobs() -> SpecimenConfig {
    SpecimenConfig::Blobs(BlobConfig::default())
}

fn tissue() -> SpecimenConfig {
    SpecimenConfig::Tissue(TissueConfig::default())
}

/// A picture of 64 × 48 pixels of 0.5 µm, each its own colour, repeated across the slide.
fn picture() -> Arc<dyn Specimen> {
    let rgb = (0..48u32)
        .flat_map(|y| {
            (0..64u32).flat_map(move |x| [(x * 4) as u8, (y * 5) as u8, ((x ^ y) * 3) as u8])
        })
        .collect();
    let picture = Picture::new(64, 48, rgb).unwrap();
    Arc::new(SlideImage::new(picture, 0.5, Layout::Repeat, Surface::FLAT, &Options::cpu()).unwrap())
}

fn bits(t: &Transmittance) -> Vec<[u32; 3]> {
    t.rgb.iter().map(|p| p.map(f32::to_bits)).collect()
}

/// Somewhere with tissue in it, for the default seed: Tetera's.
const TISSUE: PointUm = PointUm::new(1_000.0, 1_000.0);

#[test]
fn the_same_seed_gives_the_same_pixels() {
    let view = View::new(PointUm::new(-30.0, 20.0), 48, 32, 0.5);
    for config in [blobs(), tissue()] {
        let (a, b) = (build(&config), build(&config));
        let at = |s: &Arc<dyn Specimen>| s.render(&view).unwrap();
        assert_eq!(bits(&at(&a)), bits(&at(&b)), "{:?}", config.kind());
        assert_eq!(bits(&at(&a)), bits(&at(&a)), "found in its cache");
    }
    let other = |config: SpecimenConfig| match config {
        SpecimenConfig::Blobs(c) => SpecimenConfig::Blobs(BlobConfig { seed: 2, ..c }),
        SpecimenConfig::Tissue(c) => SpecimenConfig::Tissue(TissueConfig { seed: 8, ..c }),
        c => c,
    };
    let view = View::new(TISSUE, 48, 32, 0.5);
    for config in [blobs(), tissue()] {
        let a = build(&config).render(&view).unwrap();
        let b = build(&other(config.clone())).render(&view).unwrap();
        assert_ne!(bits(&a), bits(&b), "{:?}", config.kind());
    }
}

#[test]
fn tiles_meet_without_a_seam() {
    // A view on a level's own pixels about a corner of four tiles is the patch of those
    // pixels drawn whole, to the bit: each pixel is the same whichever tile drew it.
    for (specimen, level) in [
        (build(&blobs()), 3u8),
        (build(&tissue()), 0),
        (picture(), 2),
    ] {
        let p = FINEST * f64::from(1u32 << level);
        let corner = (i64::from(TILE) * 5, i64::from(TILE) * 5);
        let first = (corner.0 - 80, corner.1 - 48);
        let view = View::new(
            PointUm::new(first.0 as f64 * p, first.1 as f64 * p),
            160,
            96,
            p,
        );
        let tiled = specimen.render(&view).unwrap();
        let patch = Patch {
            level,
            first,
            size: (160, 96),
            depth: Depth::Whole,
        };
        let whole = specimen.draw(&patch).unwrap();
        assert_eq!(bits(&tiled), bits(&whole), "{:?}", specimen.kind());
        assert_eq!(specimen.cache().misses, 4, "four tiles drawn");
        assert!(
            whole.rgb.iter().any(|t| *t != [1.0; 3]),
            "{:?}: something there",
            specimen.kind()
        );
    }
}

#[test]
fn a_view_drawn_in_two_halves_matches_it_drawn_whole() {
    for (specimen, pixel) in [
        (build(&blobs()), 0.5),
        (build(&tissue()), 0.09),
        (picture(), 0.7),
    ] {
        let origin = PointUm::new(TISSUE.x - 7.3, TISSUE.y + 2.9);
        let whole = specimen.render(&View::new(origin, 40, 24, pixel)).unwrap();
        let left = specimen.render(&View::new(origin, 20, 24, pixel)).unwrap();
        let right = specimen
            .render(&View::new(
                PointUm::new(origin.x + 20.0 * pixel, origin.y),
                20,
                24,
                pixel,
            ))
            .unwrap();
        for y in 0..24 {
            for x in 0..40 {
                let half = if x < 20 {
                    left.at(x, y)
                } else {
                    right.at(x - 20, y)
                };
                let got = whole.at(x, y);
                assert!(
                    got.iter().zip(half).all(|(a, b)| (a - b).abs() < 1e-5),
                    "{:?} ({x}, {y}): {got:?} against {half:?}",
                    specimen.kind()
                );
            }
        }
    }
}

/// The light through the pixel of level 2 at `at`, of the whole section.
fn at_point(specimen: &dyn Specimen, at: PointUm) -> [f32; 3] {
    let p = FINEST * 4.0;
    let patch = Patch {
        level: 2,
        first: ((at.x / p).floor() as i64, (at.y / p).floor() as i64),
        size: (1, 1),
        depth: Depth::Whole,
    };
    specimen.draw(&patch).unwrap().rgb[0]
}

#[test]
fn every_nucleus_of_the_tissue_lies_in_a_dark_blob_of_haematoxylin() {
    let specimen = build(&tissue());
    let area = Area::new(TISSUE, PointUm::new(TISSUE.x + 150.0, TISSUE.y + 100.0));
    let nuclei = specimen.nuclei(&area).unwrap();
    assert!(nuclei.len() > 20, "{}", nuclei.len());
    for n in &nuclei {
        let [r, _, b] = at_point(specimen.as_ref(), n.centre);
        // Haematoxylin takes red more than blue: a nucleus is dark, and blue-purple.
        assert!(r < 0.75 && b > r, "{n:?}: red {r}, blue {b}");
        assert!(specimen.tissue(n.centre) > 0.0, "{n:?} on glass");
        assert!(
            (0.0..specimen.thickness(n.centre)).contains(&n.depth),
            "{n:?}"
        );
    }
    // A nucleus is darkest in the slice at its own depth.
    let n = nuclei
        .iter()
        .find(|n| (1.5..2.5).contains(&n.depth))
        .expect("one mid-section");
    let p = FINEST * 4.0;
    let slice = |first: u8| {
        specimen
            .draw(&Patch {
                level: 2,
                first: (
                    (n.centre.x / p).floor() as i64,
                    (n.centre.y / p).floor() as i64,
                ),
                size: (1, 1),
                depth: Depth::Layers { first, count: 1 },
            })
            .unwrap()
            .rgb[0][0]
    };
    let own = (n.depth / 0.5) as u8;
    assert!(slice(own) < slice(own + 4) && slice(own) < slice(own.saturating_sub(4)));
}

#[test]
fn where_the_tissue_is_not_the_slide_is_clear() {
    let specimen = build(&tissue());
    // Along a line from tissue out over glass.
    let line: Vec<PointUm> = (0..4_000)
        .map(|i| PointUm::new(f64::from(i) * 1.7, 10.0))
        .collect();
    let glass: Vec<&PointUm> = line
        .iter()
        .filter(|at| specimen.tissue(**at) == 0.0)
        .collect();
    let tissue = line
        .iter()
        .filter(|at| specimen.tissue(**at) == 1.0)
        .count();
    assert!(
        glass.len() > 100 && tissue > 100,
        "{} on glass, {tissue} on tissue",
        glass.len()
    );
    for at in glass.iter().step_by(7) {
        assert_eq!(at_point(specimen.as_ref(), **at), [1.0; 3], "{at:?}");
    }
}

#[test]
fn every_blob_is_drawn_dark_where_its_truth_says_and_nowhere_else() {
    let specimen = build(&blobs());
    let p = FINEST * 8.0;
    let first = (-300i64, -200i64);
    let patch = Patch {
        level: 3,
        first,
        size: (600, 400),
        depth: Depth::Whole,
    };
    let drawn = specimen.draw(&patch).unwrap();
    let area = patch.area();
    let around = Area::new(
        PointUm::new(area.min.x - 10.0, area.min.y - 10.0),
        PointUm::new(area.max.x + 10.0, area.max.y + 10.0),
    );
    let nuclei = specimen.nuclei(&around).unwrap();
    assert!(nuclei.len() > 5, "{}", nuclei.len());
    for n in nuclei.iter().filter(|n| area.contains(n.centre)) {
        let t = at_point(specimen.as_ref(), n.centre);
        assert!(t.iter().copied().fold(1.0, f32::min) < 0.6, "{n:?}: {t:?}");
    }
    // Each pixel darkened lies within a blob, or within a pixel of one.
    for y in 0..400u32 {
        for x in 0..600u32 {
            if drawn.at(x, y) == [1.0; 3] {
                continue;
            }
            let at = PointUm::new(
                (first.0 + i64::from(x)) as f64 * p + p / 2.0,
                (first.1 + i64::from(y)) as f64 * p + p / 2.0,
            );
            let near = nuclei.iter().any(|n| {
                let d = ((at.x - n.centre.x).powi(2) + (at.y - n.centre.y).powi(2)).sqrt();
                d <= f64::from(n.axes[0]) + p
            });
            assert!(near, "({x}, {y}) is dark, away from every blob");
        }
    }
}

#[test]
fn a_specimen_is_held_and_drawn_from_any_thread() {
    fn shared<T: Send + Sync>(_: &T) {}
    let specimen = build(&blobs());
    shared(&specimen);
    let views: Vec<View> = (0..6)
        .map(|k| View::new(PointUm::new(f64::from(k) * 37.0, -11.0), 64, 48, 0.4))
        .collect();
    let drawn: Vec<Transmittance> = std::thread::scope(|s| {
        let handles: Vec<_> = views
            .iter()
            .map(|view| {
                let specimen = Arc::clone(&specimen);
                s.spawn(move || specimen.render(view).unwrap())
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (view, t) in views.iter().zip(&drawn) {
        assert_eq!(bits(t), bits(&specimen.render(view).unwrap()));
    }
    let stats = specimen.cache();
    assert!(stats.hits > 0 && stats.misses > 0, "{stats:?}");
    assert_eq!(stats.bytes, stats.tiles as u64 * 256 * 256 * 12);
}

#[test]
fn each_kind_is_built_from_its_configuration() {
    for (config, kind) in [
        (blobs(), Kind::Blobs),
        (tissue(), Kind::Tissue),
        (SpecimenConfig::Glass(Default::default()), Kind::Glass),
    ] {
        let specimen = config.build().unwrap();
        assert_eq!(specimen.kind(), kind);
        let view = View::new(PointUm::new(0.0, 0.0), 4, 4, 1.0);
        assert_eq!(specimen.outline(&view).unwrap().len(), 16);
        assert_eq!(specimen.lower_face(PointUm::new(5.0, 5.0)), 0.0);
    }
}
