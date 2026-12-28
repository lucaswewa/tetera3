//! The targets: the error function; the micrometer's lines and the chart's patches, sharp and
//! blurred, and where each ends; a view of each drawn through the tiles, its lines and
//! patches where their truths say; their depth, outline and configuration. Ported from
//! Tetera's `targets/tests.rs`, but for its checkerboard's, and its field's, whose light is
//! the camera's here.

use super::*;
use crate::specimen::Depth;

#[test]
fn the_error_function_is_good_to_two_parts_in_ten_million() {
    for (x, want) in [
        (0.0f32, 0.0f32),
        (0.5, 0.520_499_9),
        (1.0, 0.842_700_8),
        (2.0, 0.995_322_3),
        (3.0, 0.999_977_9),
    ] {
        assert!((erf(x) - want).abs() < 2e-7, "erf({x}) = {}", erf(x));
        assert!((erf(-x) + want).abs() < 2e-7, "erf(-{x})");
    }
    assert!((phi(0.0) - 0.5).abs() < 1e-7);
    assert!((phi(1.959_964) - 0.975).abs() < 1e-6);
}

const CENTRE: [f64; 2] = [2_000.0, 3_000.0];

fn target(kind: TargetKind) -> Target {
    let config = TargetConfig {
        centre: CENTRE,
        ..TargetConfig::default()
    };
    Target::with(kind, config, &Options::cpu()).unwrap()
}

#[test]
fn the_micrometers_lines_are_dark_and_the_glass_between_clear() {
    let m = target(TargetKind::Micrometer);
    let sharp = 0.01;
    let at = |dx: f64, dy: f64, s: f32| m.transmittance(CENTRE[0] + dx, CENTRE[1] + dy, s)[0];
    assert!((at(0.0, 5.0, sharp) - 0.05).abs() < 1e-6, "on a line");
    assert!(
        (at(30.0, 5.0, sharp) - 0.05).abs() < 1e-6,
        "on another, 30 µm on"
    );
    assert!((at(5.0, 5.0, sharp) - 1.0).abs() < 1e-6, "between");
    assert!(
        (at(0.0, 0.0, sharp) - 0.0025).abs() < 1e-6,
        "where two cross"
    );
    assert!(
        (at(0.5, 5.0, sharp) - 0.525).abs() < 1e-3,
        "at a line's edge, half"
    );
    assert!(
        (at(1_200.0, 5.0, sharp) - 1.0).abs() < 1e-6,
        "beyond the grid"
    );
    assert!((at(-1_200.0, 0.0, sharp) - 1.0).abs() < 1e-6);
    // Blurred by 1 µm: the line's middle sees 0.95 of Φ(0.5) − Φ(−0.5) less, and the lines
    // across it, 5 µm away, a few millionths.
    let blurred = 1.0 - 0.95 * (phi(0.5) - phi(-0.5));
    assert!((at(0.0, 5.0, 1.0) - blurred).abs() < 1e-5);
    assert!(
        (at(0.3, 5.0, 1.0) - at(-0.3, 5.0, 1.0)).abs() < 1e-6,
        "symmetric"
    );
    assert_eq!(
        m.transmittance(CENTRE[0], CENTRE[1] + 5.0, sharp),
        [at(0.0, 5.0, sharp); 3],
        "grey"
    );
}

#[test]
fn the_charts_patches_are_their_values_and_the_glass_around_clear() {
    let c = target(TargetKind::ColourChart);
    for j in 0..CHART_ROWS {
        for i in 0..CHART_COLUMNS {
            let p = patch_centre(CENTRE, i, j);
            let t = c.transmittance(p.x, p.y, 0.5);
            let want = CHART[j * CHART_COLUMNS + i];
            for k in 0..3 {
                assert!((t[k] - want[k]).abs() < 1e-6, "patch ({i}, {j}): {t:?}");
            }
            // 70 µm from the middle, still within it; 90 µm, in the gap.
            assert!((c.transmittance(p.x + 70.0, p.y, 0.5)[1] - want[1]).abs() < 1e-6);
            assert!((c.transmittance(p.x, p.y - 90.0, 0.5)[0] - 1.0).abs() < 1e-6);
        }
    }
    assert_eq!(
        patch_centre(CENTRE, 0, 0),
        PointUm::new(2_000.0 - 450.0, 3_000.0 - 270.0)
    );
    assert_eq!(
        c.transmittance(5_000.0, 3_000.0, 0.5),
        [1.0; 3],
        "off the chart"
    );
    // A patch's edge, blurred: half its value's way from the glass.
    let p = patch_centre(CENTRE, 0, 3);
    let edge = c.transmittance(p.x - 75.0, p.y, 2.0)[0];
    assert!((edge - (1.0 + (0.90 - 1.0) * 0.5)).abs() < 1e-4, "{edge}");
}

#[test]
fn the_micrometers_grid_ends_at_its_last_lines_and_the_chart_at_its_patches() {
    let sharp = 0.01;
    let t = |kind, rx: f32, ry: f32| transmittance(kind, &CHART, rx, ry, sharp);
    let micrometer = TargetKind::Micrometer;
    // The last lines, 1 mm from the centre each way, dark across.
    for (rx, ry) in [
        (1_000.0, 5.0),
        (-1_000.0, 5.0),
        (5.0, 1_000.0),
        (5.0, -1_000.0),
    ] {
        assert!(
            (t(micrometer, rx, ry)[0] - 0.05).abs() < 1e-6,
            "({rx}, {ry})"
        );
    }
    // Their outer edges half seen; beyond, clear glass, along either axis.
    assert!((t(micrometer, 1_000.5, 5.0)[0] - 0.525).abs() < 1e-3);
    assert!((t(micrometer, 5.0, 1_000.5)[0] - 0.525).abs() < 1e-3);
    for (rx, ry) in [
        (1_200.0, 0.0),
        (0.0, 1_200.0),
        (0.0, -1_200.0),
        (1_000.6, 5.0),
        (5.0, 1_000.6),
    ] {
        assert_eq!(t(micrometer, rx, ry), [1.0; 3], "({rx}, {ry})");
    }
    // The chart: clear glass beyond its outer patches, level with a row of them or a column.
    for (rx, ry) in [(600.0, 90.0), (-600.0, 90.0), (90.0, 420.0), (90.0, -420.0)] {
        assert_eq!(t(TargetKind::ColourChart, rx, ry), [1.0; 3], "({rx}, {ry})");
    }
}

/// The centres of the dark runs along `line`, a transmittance a sample, by the centroid of
/// their darkness, in samples: each run of samples darker than `below`. A run the line's
/// ends cut has none.
fn dark_centres(line: &[f32], below: f32) -> Vec<f64> {
    let mut centres = Vec::new();
    let mut run: Vec<(usize, f64)> = Vec::new();
    for (k, &t) in line.iter().enumerate() {
        if t < below {
            run.push((k, f64::from(1.0 - t)));
        } else if !run.is_empty() {
            if run[0].0 > 0 {
                let w: f64 = run.iter().map(|(_, d)| d).sum();
                centres.push(run.iter().map(|(k, d)| *k as f64 * d).sum::<f64>() / w);
            }
            run.clear();
        }
    }
    centres
}

#[test]
fn a_views_lines_fall_on_the_micrometers_pitch_at_any_scale() {
    let m = target(TargetKind::Micrometer);
    // At 10× and 20×'s pixels, and one between levels, a view 5 µm off the lines either way.
    for pixel in [0.345, 0.172_5, 0.25] {
        let (w, h) = (300u32, 8u32);
        let origin = PointUm::new(CENTRE[0] - 40.0, CENTRE[1] + 3.0);
        let view = View::new(origin, w, h, pixel);
        let drawn = m.render(&view).unwrap();
        let row: Vec<f32> = (0..w as usize)
            .map(|i| drawn.rgb[w as usize * 4 + i][0])
            .collect();
        // Every sample a line darkens at all, so that none of its edge is cut off.
        let found = dark_centres(&row, 0.999);
        assert!(found.len() >= 5, "{pixel}: {found:?}");
        for c in found {
            // A pixel's middle at origin + (c + ½) p, within a tenth of a pixel of a line.
            let x = origin.x + (c + 0.5) * pixel - CENTRE[0];
            let off = x - MICROMETER_PITCH * (x / MICROMETER_PITCH).round();
            assert!(off.abs() < 0.1 * pixel, "{pixel}: a line at {x} µm");
        }
    }
}

#[test]
fn a_views_patches_are_the_charts_values_where_its_layout_puts_them() {
    let c = target(TargetKind::ColourChart);
    for (i, j) in [(0, 0), (3, 1), (5, 3)] {
        let p = patch_centre(CENTRE, i, j);
        let view = View::new(PointUm::new(p.x - 40.0, p.y - 40.0), 32, 32, 2.5);
        let drawn = c.render(&view).unwrap();
        let want = CHART[j * CHART_COLUMNS + i];
        for t in &drawn.rgb {
            for k in 0..3 {
                assert!((t[k] - want[k]).abs() < 1e-5, "patch ({i}, {j}): {t:?}");
            }
        }
    }
}

#[test]
fn a_target_is_thin_and_a_depth_takes_its_share() {
    let m = target(TargetKind::Micrometer);
    let patch = Patch {
        level: 3,
        first: (
            (CENTRE[0] / 0.32) as i64 - 16,
            (CENTRE[1] / 0.32) as i64 + 4,
        ),
        size: (32, 4),
        depth: Depth::Whole,
    };
    let whole = m.draw(&patch).unwrap();
    assert!(whole.rgb.iter().any(|t| t[0] < 0.5), "a line in it");
    let none = m
        .draw(&Patch {
            depth: Depth::Layers { first: 1, count: 2 },
            ..patch
        })
        .unwrap();
    assert_eq!(none, Transmittance::clear(32, 4), "above the target");
    assert_eq!(m.thickness(m.centre()), THIN);
    let near = PointUm::new(m.centre().x + 100.0, m.centre().y + 100.0);
    assert!(m.nuclei(&Area::new(m.centre(), near)).unwrap().is_empty());
    assert_eq!(m.kind(), Kind::Micrometer);
    assert_eq!(target(TargetKind::ColourChart).kind(), Kind::ColourChart);
    assert_eq!(m.target(), TargetKind::Micrometer);
    assert_eq!(m.renderer(), None, "the CPU's, in tests");
}

#[test]
fn each_targets_outline_is_where_it_darkens() {
    let m = target(TargetKind::Micrometer);
    let at = |t: &Target, dx: f64, dy: f64| t.tissue(PointUm::new(CENTRE[0] + dx, CENTRE[1] + dy));
    assert_eq!(at(&m, 20.0, 4.0), 1.0, "on a line");
    assert_eq!(at(&m, 4.0, 30.4), 1.0, "on one across");
    assert_eq!(at(&m, 4.0, 4.0), 0.0, "between");
    assert_eq!(at(&m, 1_100.0, 0.0), 0.0, "beyond");
    let c = target(TargetKind::ColourChart);
    assert_eq!(at(&c, 90.0, 90.0 + 50.0), 1.0, "within a patch");
    assert_eq!(at(&c, 0.0, 0.0), 0.0, "in a gap");
    assert_eq!(at(&c, 600.0, 90.0), 0.0, "beyond the chart");
}

#[test]
fn a_target_lies_within_reach_on_a_surface_there_is() {
    for centre in [[REACH * 2.0, 0.0], [0.0, f64::NAN]] {
        let config = TargetConfig {
            centre,
            ..TargetConfig::default()
        };
        assert!(Target::with(TargetKind::Micrometer, config, &Options::cpu()).is_err());
    }
    let steep = TargetConfig {
        surface: Surface {
            tilt: [Surface::MOST_TILT * 2.0, 0.0],
            ..Surface::FLAT
        },
        ..TargetConfig::default()
    };
    assert!(Target::with(TargetKind::ColourChart, steep, &Options::cpu()).is_err());
    let tilted = TargetConfig {
        surface: Surface {
            tilt: [3.0, -1.0],
            ..Surface::FLAT
        },
        ..TargetConfig::default()
    };
    let t = Target::with(TargetKind::ColourChart, tilted, &Options::cpu()).unwrap();
    assert_eq!(t.surface(), tilted.surface);
    assert_eq!(t.config(), &tilted);
}
