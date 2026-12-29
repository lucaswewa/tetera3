//! What the matrix says of the camera against the stage: a pixel's size, its turn, its
//! mirror, and how far from square it is (ADR-0041, 6).

use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// What a mapping's matrix says of the camera against the stage, read from its negative,
/// `A = −image_to_stage`: the stage's move that brings a pixel's offset from the middle to the
/// middle. `A` is as near as it can be to `pixel_um · R(rotation_deg) · F`, `R` a turn
/// counter-clockwise as the image is seen, x to the right and y down, and `F` the identity,
/// or the reversal of the image's x where it is mirrored: as P3.08's simulator turns its camera
/// after its mirror, so that on the simulator, with no axis of the stage reversed, the turn and
/// the mirror are its mount's.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    /// A pixel's side on the stage, µm: the scale of the nearest turn.
    pub pixel_um: f64,
    /// The image's turn against the stage's axes, degrees, from −180 to 180.
    pub rotation_deg: f64,
    /// Whether the image is mirrored against the stage: the matrix's determinant is negative.
    pub mirrored: bool,
    /// How much longer a pixel is across than down, on the stage, as a share of the two's
    /// mean: 0 for a square one, negative for one longer down.
    pub anisotropy: f64,
    /// How far the image's axes lie from square on the stage, degrees: 0 where its down is a
    /// quarter turn from its across, positive where it is more.
    pub skew_deg: f64,
}

impl Geometry {
    /// The geometry of `image_to_stage`, a mapping's matrix by rows.
    pub fn of(image_to_stage: &[[f64; 2]; 2]) -> Geometry {
        let [[a, b], [c, d]] = image_to_stage.map(|row| row.map(|v| -v));
        let mirrored = a * d - b * c < 0.0;
        // Reversing the image's x undoes the mirror: A·F, F the reversal.
        let (a, c) = if mirrored { (-a, -c) } else { (a, c) };
        // The nearest turn and scale to [[a, b], [c, d]]: s·[[cos, −sin], [sin, cos]].
        let (cos, sin) = ((a + d) / 2.0, (c - b) / 2.0);
        let (across, down) = (a.hypot(c), b.hypot(d));
        let mean = (across + down) / 2.0;
        Geometry {
            pixel_um: cos.hypot(sin),
            rotation_deg: sin.atan2(cos).to_degrees(),
            mirrored,
            anisotropy: if mean > 0.0 {
                (across - down) / mean
            } else {
                0.0
            },
            skew_deg: wrapped(d.atan2(b) - c.atan2(a) - FRAC_PI_2).to_degrees(),
        }
    }
}

/// `radians`, from −π to π.
fn wrapped(radians: f64) -> f64 {
    let r = radians.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera's matrix as P3.08's simulator has it: `pixel` µm, turned `degrees` on its mount
    /// after its mirror, `flipped`, over a stage none of whose axes is reversed.
    fn mounted(pixel: f64, degrees: f64, flipped: bool) -> [[f64; 2]; 2] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let f = if flipped { -1.0 } else { 1.0 };
        let mount = [[cos * f, -sin], [sin * f, cos]];
        mount.map(|row| row.map(|v| -pixel * v))
    }

    fn close(a: f64, b: f64, within: f64) -> bool {
        (a - b).abs() <= within
    }

    #[test]
    fn the_turn_the_mirror_and_the_pixel_are_the_mounts() {
        for degrees in [-179.0, -120.0, -30.0, 0.0, 0.5, 30.0, 90.0, 179.0] {
            for flipped in [false, true] {
                let geometry = Geometry::of(&mounted(0.24, degrees, flipped));
                let said = format!("{degrees}° {flipped}: {geometry:?}");
                assert!(close(geometry.pixel_um, 0.24, 1e-12), "{said}");
                assert!(close(geometry.rotation_deg, degrees, 1e-9), "{said}");
                assert_eq!(geometry.mirrored, flipped, "{said}");
                assert!(close(geometry.anisotropy, 0.0, 1e-12), "{said}");
                assert!(close(geometry.skew_deg, 0.0, 1e-9), "{said}");
            }
        }
    }

    #[test]
    fn a_stage_axis_reversed_mirrors_the_image_and_turns_it_back() {
        // P3.08's truth for a camera turned 30° and mirrored over a stage whose x runs the
        // other way: the two reversals cancel, and the turn is the other way.
        let [[a, b], [c, d]] = mounted(0.24, 30.0, true);
        let geometry = Geometry::of(&[[-a, -b], [c, d]]);
        assert!(!geometry.mirrored, "{geometry:?}");
        assert!(close(geometry.rotation_deg, -30.0, 1e-9), "{geometry:?}");
        assert!(close(geometry.pixel_um, 0.24, 1e-12), "{geometry:?}");
    }

    #[test]
    fn a_pixel_longer_across_and_axes_off_square_are_measured() {
        // Across 0.25 µm and down 0.2 µm along the stage's axes, the content moving the other
        // way: 0.25 against 0.2 is 0.05 over their mean, 0.225.
        let stretched = Geometry::of(&[[-0.25, 0.0], [0.0, -0.2]]);
        assert!(
            close(stretched.anisotropy, 0.05 / 0.225, 1e-12),
            "{stretched:?}"
        );
        assert!(close(stretched.rotation_deg, 0.0, 1e-12), "{stretched:?}");
        assert!(close(stretched.skew_deg, 0.0, 1e-12), "{stretched:?}");
        // Down leaning 2° further from across than a quarter turn.
        let (sin, cos) = 92f64.to_radians().sin_cos();
        let skewed = Geometry::of(&[[-0.24, -0.24 * cos], [0.0, -0.24 * sin]]);
        assert!(close(skewed.skew_deg, 2.0, 1e-9), "{skewed:?}");
        assert!(close(skewed.anisotropy, 0.0, 1e-12), "{skewed:?}");
        assert!(!skewed.mirrored);
    }

    #[test]
    fn its_json_names_each_part() {
        let geometry = Geometry::of(&mounted(0.5, 90.0, false));
        let json = serde_json::to_value(geometry).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "anisotropy",
                "mirrored",
                "pixel_um",
                "rotation_deg",
                "skew_deg"
            ]
        );
        assert_eq!(serde_json::from_value::<Geometry>(json).unwrap(), geometry);
    }
}
