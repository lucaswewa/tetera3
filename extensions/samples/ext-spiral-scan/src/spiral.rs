//! The points of an Archimedean spiral, from its middle.

use std::f64::consts::TAU;

/// The points of an Archimedean spiral (r = bθ) from its middle, as offsets in µm: its
/// turns `spacing` apart, and the points as far apart along it, so the first is the middle
/// itself. A straight line between two points is a little shorter than the arc, the more so
/// the more the spiral curls: most of all in its middle.
///
/// A point's angle is found from the spiral's length to it, b/2 (θ√(1 + θ²) + asinh θ), by
/// Newton's method, from the angle before it (E. W. Weisstein, "Archimedes' Spiral",
/// MathWorld).
pub fn spiral(spacing: f64) -> impl Iterator<Item = [f64; 2]> {
    let mut angle = 0.0_f64;
    (0_u32..).map(move |n| {
        // Over b: the length to point n, and the length's slope.
        let length = f64::from(n) * TAU;
        for _ in 0..50 {
            let root = angle.hypot(1.0);
            let step = (0.5 * (angle * root + angle.asinh()) - length) / root;
            angle -= step;
            if step.abs() < 1e-12 {
                break;
            }
        }
        let r = spacing / TAU * angle;
        [r * angle.cos(), r * angle.sin()]
    })
}
