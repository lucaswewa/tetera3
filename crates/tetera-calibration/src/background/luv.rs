//! CIE 1976 L\*u\*v\*, from linear red, green and blue, each a share of the white's.
//!
//! Ported from microscope's `crates/microscope-core/src/background.rs` (P27), whose
//! `Luv::from_rgb8` decoded 8-bit sRGB first. A raw frame's counts are linear in the light
//! already, so here they are converted as they are, once divided by the white (ADR-0043, 16).

/// The D65 white's chromaticity, u′ and v′: sRGB's white, which the conversion is against.
pub(crate) const WHITE: (f64, f64) = (0.197_839_8, 0.468_336_0);

/// The CIE's ε: below it, L\* is [`KAPPA`] times the luminance, not its cube root's line.
const EPSILON: f64 = 0.008_856;

/// The CIE's κ.
const KAPPA: f64 = 903.3;

/// L\* of the luminance `y`, a share of the white's: 100 at the white's own.
pub(crate) fn lightness(y: f64) -> f64 {
    if y > EPSILON {
        116.0 * y.cbrt() - 16.0
    } else {
        KAPPA * y
    }
}

/// L\*, u\* and v\* of linear `rgb`, each channel a share of the white's: `[1, 1, 1]` is the
/// white, at L\* 100, and any grey has u\* and v\* of 0.
pub(crate) fn luv([r, g, b]: [f64; 3]) -> [f64; 3] {
    // sRGB's primaries to XYZ, under D65.
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;
    let l = lightness(y);
    let d = x + 15.0 * y + 3.0 * z;
    let (u, v) = if d > 0.0 {
        (4.0 * x / d, 9.0 * y / d)
    } else {
        WHITE
    };
    [l, 13.0 * l * (u - WHITE.0), 13.0 * l * (v - WHITE.1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sRGB's decoding of an 8-bit level: what microscope's conversion did first, so that its
    /// published values test the linear conversion here.
    fn srgb(level: u8) -> f64 {
        let c = f64::from(level) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn of_srgb(rgb: [u8; 3]) -> [f64; 3] {
        luv(rgb.map(srgb))
    }

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|c| (a[c] - b[c]).abs() < 0.05)
    }

    #[test]
    fn converts_linear_rgb_to_cie_luv() {
        // White and black, and the primaries' published values.
        let white = luv([1.0; 3]);
        assert!(close(white, [100.0, 0.0, 0.0]), "{white:?}");
        assert!(close(luv([0.0; 3]), [0.0, 0.0, 0.0]));
        for (rgb, published) in [
            ([255, 0, 0], [53.24, 175.01, 37.76]),
            ([0, 255, 0], [87.73, -83.07, 107.40]),
            ([0, 0, 255], [32.30, -9.40, -130.34]),
        ] {
            let found = of_srgb(rgb);
            assert!(close(found, published), "{rgb:?}: {found:?}");
        }
        // sRGB's mid-grey is half as light as white, and colourless.
        let grey = of_srgb([119; 3]);
        assert!((grey[0] - 50.05).abs() < 0.05, "{grey:?}");
        assert!(grey[1].abs() < 1e-3 && grey[2].abs() < 1e-3, "{grey:?}");
    }

    #[test]
    fn a_grey_is_colourless_however_light_as_a_vignetted_view_is() {
        // The empty view divided by its white: about 1 at its middle, darker to its corners,
        // and a little over 1 where it is brighter than its mean.
        for share in [0.05, 0.3, 0.7, 1.0, 1.25] {
            let [l, u, v] = luv([share; 3]);
            assert!(u.abs() < 1e-3 && v.abs() < 1e-3, "{share}: {u}, {v}");
            assert!((l - lightness(share)).abs() < 1e-4, "{share}: {l}");
        }
        assert!(
            lightness(1.25) > 100.0,
            "brighter than the white is past 100"
        );
    }

    #[test]
    fn lightness_joins_its_two_pieces_at_epsilon() {
        let below = lightness(EPSILON);
        let above = lightness(EPSILON + 1e-9);
        assert!((below - above).abs() < 0.01, "{below} {above}");
        assert_eq!(lightness(0.0), 0.0);
    }
}
