//! Colour: linear light and sRGB. A specimen's transmittance is linear, the share of the
//! light that passes; a colour someone picks or a picture holds is sRGB, as a screen shows
//! it. A colour `c` as sRGB is the specimen's transmittance `decode(c)` in each channel, so
//! that over white light, at full exposure and an sRGB display, it shows as `c` again.

use std::sync::LazyLock;

/// A transmittance as 8-bit sRGB, each channel held to 0 to 1 first. Ported from Tetera's
/// simulator.
pub fn srgb8(t: [f32; 3]) -> [u8; 3] {
    t.map(encode)
}

/// One channel's linear value as 8-bit sRGB: held to 0 to 1, then encoded and rounded.
pub fn encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let e = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0).round() as u8
}

/// Each 8-bit sRGB value's linear light, worked out once.
static DECODED: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|k| {
        let e = k as f32 / 255.0;
        if e <= 0.040_45 {
            e / 12.92
        } else {
            ((e + 0.055) / 1.055).powf(2.4)
        }
    })
});

/// One 8-bit sRGB channel's linear light, 0 to 1.
pub fn decode(c: u8) -> f32 {
    DECODED[usize::from(c)]
}

/// An 8-bit sRGB colour's linear light.
pub fn linear(c: [u8; 3]) -> [f32; 3] {
    c.map(decode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_srgb_value_decodes_and_encodes_back_to_itself() {
        for c in 0..=255u8 {
            assert_eq!(encode(decode(c)), c, "{c}");
        }
        assert_eq!((decode(0), decode(255)), (0.0, 1.0));
        // Mid-grey on a screen is about a fifth of the light.
        assert!((decode(128) - 0.2158).abs() < 1e-3, "{}", decode(128));
        // Rising, and steepest in the light.
        assert!((1..=255u8).all(|c| decode(c) > decode(c - 1)));
        assert_eq!(linear([0, 128, 255]), [0.0, decode(128), 1.0]);
    }

    #[test]
    fn encoding_holds_its_value_to_zero_to_one() {
        assert_eq!(srgb8([1.0, 0.0, 0.5]), [255, 0, 188]);
        assert_eq!(srgb8([0.002, 2.0, -1.0]), [7, 255, 0]);
        assert_eq!(encode(f32::NAN), 0, "nothing for no number");
    }
}
