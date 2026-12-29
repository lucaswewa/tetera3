//! Colour science: sRGB's white, CIELAB's two branches, and ΔE00 on Sharma, Wu and Dalal's
//! 34 pairs.

use super::*;

#[test]
fn srgbs_white_is_d65s_and_its_lightness_100() {
    let w = white();
    assert!(
        (w[0] - 0.9505).abs() < 1e-9 && (w[1] - 1.0).abs() < 1e-9 && (w[2] - 1.089).abs() < 1e-9
    );
    let l = srgb_lab([1.0; 3]);
    assert!(
        (l[0] - 100.0).abs() < 1e-9 && l[1].abs() < 1e-9 && l[2].abs() < 1e-9,
        "{l:?}"
    );
    // A grey has no colour; 18 % grey's lightness is about 49.5.
    let grey = srgb_lab([0.18; 3]);
    assert!(grey[1].abs() < 1e-9 && grey[2].abs() < 1e-9);
    assert!((grey[0] - 49.496).abs() < 1e-3, "{grey:?}");
    // Below (6/29)³ of the white, the line: L* = 24389/27 · Y.
    let dark = lab([0.001 * w[0], 0.001, 0.001 * w[2]], w);
    assert!((dark[0] - 24_389.0 / 27.0 * 0.001).abs() < 1e-9, "{dark:?}");
    // sRGB's red, as tables give it, to within the matrix's four decimals.
    let red = srgb_lab([1.0, 0.0, 0.0]);
    assert!(
        (red[0] - 53.24).abs() < 0.05
            && (red[1] - 80.09).abs() < 0.05
            && (red[2] - 67.20).abs() < 0.05,
        "{red:?}"
    );
}

/// Sharma, Wu and Dalal's (2005) test data: two CIELAB colours and their ΔE00, to four
/// decimals.
const PAIRS: [([f64; 3], [f64; 3], f64); 34] = [
    ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
    ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
    ([50.0, 2.8361, -74.0200], [50.0, 0.0, -82.7485], 3.4412),
    ([50.0, -1.3802, -84.2814], [50.0, 0.0, -82.7485], 1.0000),
    ([50.0, -1.1848, -84.8006], [50.0, 0.0, -82.7485], 1.0000),
    ([50.0, -0.9009, -85.5211], [50.0, 0.0, -82.7485], 1.0000),
    ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
    ([50.0, -1.0, 2.0], [50.0, 0.0, 0.0], 2.3669),
    ([50.0, 2.4900, -0.0010], [50.0, -2.4900, 0.0009], 7.1792),
    ([50.0, 2.4900, -0.0010], [50.0, -2.4900, 0.0010], 7.1792),
    ([50.0, 2.4900, -0.0010], [50.0, -2.4900, 0.0011], 7.2195),
    ([50.0, 2.4900, -0.0010], [50.0, -2.4900, 0.0012], 7.2195),
    ([50.0, -0.0010, 2.4900], [50.0, 0.0009, -2.4900], 4.8045),
    ([50.0, -0.0010, 2.4900], [50.0, 0.0010, -2.4900], 4.8045),
    ([50.0, -0.0010, 2.4900], [50.0, 0.0011, -2.4900], 4.7461),
    ([50.0, 2.5000, 0.0], [50.0, 0.0, -2.5000], 4.3065),
    ([50.0, 2.5000, 0.0], [73.0, 25.0, -18.0], 27.1492),
    ([50.0, 2.5000, 0.0], [61.0, -5.0, 29.0], 22.8977),
    ([50.0, 2.5000, 0.0], [56.0, -27.0, -3.0], 31.9030),
    ([50.0, 2.5000, 0.0], [58.0, 24.0, 15.0], 19.4535),
    ([50.0, 2.5000, 0.0], [50.0, 3.1736, 0.5854], 1.0000),
    ([50.0, 2.5000, 0.0], [50.0, 3.2972, 0.0], 1.0000),
    ([50.0, 2.5000, 0.0], [50.0, 1.8634, 0.5757], 1.0000),
    ([50.0, 2.5000, 0.0], [50.0, 3.2592, 0.3350], 1.0000),
    (
        [60.2574, -34.0099, 36.2677],
        [60.4626, -34.1751, 39.4387],
        1.2644,
    ),
    (
        [63.0109, -31.0961, -5.8663],
        [62.8187, -29.7946, -4.0864],
        1.2630,
    ),
    (
        [61.2901, 3.7196, -5.3901],
        [61.4292, 2.2480, -4.9620],
        1.8731,
    ),
    (
        [35.0831, -44.1164, 3.7933],
        [35.0232, -40.0716, 1.5901],
        1.8645,
    ),
    (
        [22.7233, 20.0904, -46.6940],
        [23.0331, 14.9730, -42.5619],
        2.0373,
    ),
    (
        [36.4612, 47.8580, 18.3852],
        [36.2715, 50.5065, 21.2231],
        1.4146,
    ),
    (
        [90.8027, -2.0831, 1.4410],
        [91.1528, -1.6435, 0.0447],
        1.4441,
    ),
    (
        [90.9257, -0.5406, -0.9208],
        [88.6381, -0.8985, -0.7239],
        1.5381,
    ),
    (
        [6.7747, -0.2908, -2.4247],
        [5.8714, -0.0985, -2.2286],
        0.6377,
    ),
    (
        [2.0776, 0.0795, -1.1350],
        [0.9033, -0.0636, -0.5514],
        0.9082,
    ),
];

#[test]
fn delta_e00_is_sharma_wu_and_dalals_on_their_pairs() {
    for (i, (first, second, want)) in PAIRS.iter().enumerate() {
        let got = delta_e00(*first, *second);
        assert!(
            (got - want).abs() < 5e-5,
            "pair {}: {got}, not {want}",
            i + 1
        );
        let back = delta_e00(*second, *first);
        assert!((back - got).abs() < 1e-12, "pair {}: not symmetric", i + 1);
    }
    assert_eq!(delta_e00([50.0, 10.0, -5.0], [50.0, 10.0, -5.0]), 0.0);
    // Between sRGB colours, through CIELAB.
    assert!(delta_e00_srgb([0.5; 3], [0.5; 3]) == 0.0);
    assert!(delta_e00_srgb([0.5, 0.5, 0.5], [0.52, 0.5, 0.5]) > 0.5);
}

#[test]
fn delta_e00_is_symmetric_across_every_pair_of_hues_and_continuous_where_b_is_0() {
    // Two colours of every pair of hues 5° apart: ΔE00 the same either way round, the
    // rotation term's included, which is largest where their mean hue is near 275°.
    let polar = |l: f64, c: f64, h: f64| {
        let h = h.to_radians();
        [l, c * h.cos(), c * h.sin()]
    };
    for i in 0..72 {
        for j in 0..72 {
            let (h1, h2) = (f64::from(i) * 5.0 + 0.7, f64::from(j) * 5.0 + 2.9);
            let (x, y) = (polar(50.0, 30.0, h1), polar(55.0, 12.0, h2));
            let (there, back) = (delta_e00(x, y), delta_e00(y, x));
            assert!(
                (there - back).abs() < 1e-9,
                "{h1}° and {h2}°: {there} and {back}"
            );
        }
    }
    // A hue of 180°, b = 0 with a below 0, as b just above 0 has it.
    let other = [60.0, 5.0, -20.0];
    let on = delta_e00([50.0, -10.0, 0.0], other);
    let near = delta_e00([50.0, -10.0, 1e-9], other);
    assert!((on - near).abs() < 1e-6, "{on} and {near}");
}

#[test]
fn hues_differ_the_short_way_round_and_meet_halfway() {
    for (h1, h2, d) in [
        (10.0, 30.0, 20.0),
        (30.0, 10.0, -20.0),
        (350.0, 10.0, 20.0),
        (10.0, 350.0, -20.0),
        (0.0, 179.0, 179.0),
    ] {
        assert!((hue_difference(h1, h2) - d).abs() < 1e-12, "{h1} to {h2}");
    }
    assert!((hue_difference(90.0, 270.0).abs() - 180.0).abs() < 1e-12);
    assert_eq!(mean_hue(40.0, false), 20.0);
    assert!((mean_hue(360.0, true) - 0.0).abs() < 1e-12, "350° and 10°");
    assert!((mean_hue(200.0, true) - 280.0).abs() < 1e-12, "195° and 5°");
    assert!(
        (mean_hue(500.0, true) - 70.0).abs() < 1e-12,
        "350° and 150°"
    );
}
