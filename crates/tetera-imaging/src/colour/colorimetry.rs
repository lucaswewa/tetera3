//! Colour science, for the colour matrix's fit and its report: linear sRGB to CIE XYZ by
//! IEC 61966-2-1's matrix, XYZ to CIELAB against a white, and the colour difference ΔE00,
//! CIEDE2000, as Sharma, Wu and Dalal (2005) implement it. Ported from Tetera's
//! `colorimetry.rs` (its P1.18b), unchanged.

/// IEC 61966-2-1's matrix from linear sRGB to CIE XYZ, row by row: X, Y and Z.
pub const SRGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.4124, 0.3576, 0.1805],
    [0.2126, 0.7152, 0.0722],
    [0.0193, 0.1192, 0.9505],
];

/// Linear sRGB to CIE XYZ.
pub fn xyz(rgb: [f64; 3]) -> [f64; 3] {
    SRGB_TO_XYZ.map(|row| row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2])
}

/// D65's white as sRGB has it, its (1, 1, 1), in XYZ.
pub fn white() -> [f64; 3] {
    xyz([1.0; 3])
}

/// CIE XYZ to CIELAB, against `white`.
pub fn lab(xyz: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    const D: f64 = 6.0 / 29.0;
    let f = |t: f64| {
        if t > D * D * D {
            t.cbrt()
        } else {
            t / (3.0 * D * D) + 4.0 / 29.0
        }
    };
    let [fx, fy, fz] = [0, 1, 2].map(|i| f(xyz[i] / white[i]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// Linear sRGB to CIELAB, against sRGB's white.
pub fn srgb_lab(rgb: [f64; 3]) -> [f64; 3] {
    lab(xyz(rgb), white())
}

/// The colour difference ΔE00 between two CIELAB colours, its weights kL, kC and kH 1.
pub fn delta_e00(first: [f64; 3], second: [f64; 3]) -> f64 {
    let [l1, a1, b1] = first;
    let [l2, a2, b2] = second;
    let seventh = |c: f64| {
        let c7 = c.powi(7);
        (c7 / (c7 + 25f64.powi(7))).sqrt()
    };
    let g = 0.5 * (1.0 - seventh((a1.hypot(b1) + a2.hypot(b2)) / 2.0));
    let (a1, a2) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1, c2) = (a1.hypot(b1), a2.hypot(b2));
    // Where either colour has no chroma, its hue is arbitrary: ΔH′ is 0 through √(C′₁C′₂),
    // and the mean hue counts only through ΔH′, so Sharma's special cases change nothing.
    let hue = |b: f64, a: f64| b.atan2(a).to_degrees().rem_euclid(360.0);
    let (h1, h2) = (hue(b1, a1), hue(b2, a2));
    let (dl, dc) = (l2 - l1, c2 - c1);
    let dh = 2.0 * (c1 * c2).sqrt() * (hue_difference(h1, h2).to_radians() / 2.0).sin();
    let l = (l1 + l2) / 2.0;
    let c = (c1 + c2) / 2.0;
    let h = mean_hue(h1 + h2, (h1 - h2).abs() > 180.0);
    let cos = |deg: f64| deg.to_radians().cos();
    let t = 1.0 - 0.17 * cos(h - 30.0) + 0.24 * cos(2.0 * h) + 0.32 * cos(3.0 * h + 6.0)
        - 0.20 * cos(4.0 * h - 63.0);
    let rotation = 30.0 * (-((h - 275.0) / 25.0).powi(2)).exp();
    let rt = -(2.0 * rotation).to_radians().sin() * 2.0 * seventh(c);
    let l50 = (l - 50.0).powi(2);
    let sl = 1.0 + 0.015 * l50 / (20.0 + l50).sqrt();
    let sc = 1.0 + 0.045 * c;
    let sh = 1.0 + 0.015 * c * t;
    let (dl, dc, dh) = (dl / sl, dc / sc, dh / sh);
    (dl * dl + dc * dc + dh * dh + rt * dc * dh).sqrt()
}

/// The difference from hue `h1` to `h2`, degrees, the short way round: −180 up to 180.
/// Sharma's branches give +180 for hues exactly 180° apart, which squares the same, and
/// counts otherwise only through the rotation term, nil there.
fn hue_difference(h1: f64, h2: f64) -> f64 {
    (h2 - h1 + 180.0).rem_euclid(360.0) - 180.0
}

/// The mean of two hues, degrees, `sum` their sum: their midpoint, or, `apart` by more than
/// 180°, the midpoint the other way round the circle.
fn mean_hue(sum: f64, apart: bool) -> f64 {
    if apart {
        (sum / 2.0 - 180.0).rem_euclid(360.0)
    } else {
        sum / 2.0
    }
}

/// ΔE00 between two linear sRGB colours.
pub fn delta_e00_srgb(first: [f64; 3], second: [f64; 3]) -> f64 {
    delta_e00(srgb_lab(first), srgb_lab(second))
}

#[cfg(test)]
mod tests;
