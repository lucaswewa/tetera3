//! What the tests share: an image with something in it for a JPEG to lose.

use crate::pixels::Colour;

/// A `width × height` image of `colour`, packed, the same every time: smooth ramps,
/// squares with hard edges in the right half, and a little noise, so that a JPEG of it
/// loses more at a lower quality, and more colour at a coarser subsampling.
pub fn pattern(colour: Colour, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width.max(2) - 1, height.max(2) - 1);
    let mut samples = Vec::with_capacity(width as usize * height as usize * colour.bytes());
    for y in 0..height {
        for x in 0..width {
            let ramp_x = x * 255 / w;
            let ramp_y = y * 255 / h;
            // Squares of 24 pixels, light and dark in turn, in the right half.
            let square = match (x > width / 2, (x / 24 + y / 24) % 2) {
                (true, 0) => 60,
                (true, _) => -60,
                (false, _) => 0,
            };
            let rgb = [
                ramp_x as i32 + square,
                ramp_y as i32 - square,
                (255 - (ramp_x + ramp_y) / 2) as i32 + square / 2,
            ];
            match colour {
                Colour::Rgb => {
                    for (c, value) in rgb.into_iter().enumerate() {
                        samples.push(clamp(value + noise(x, y, c as u32)));
                    }
                }
                Colour::Grey => {
                    let grey = (rgb[0] * 2 + rgb[1] * 5 + rgb[2]) / 8;
                    samples.push(clamp(grey + noise(x, y, 0)));
                }
            }
        }
    }
    samples
}

/// -4 to 4, from a hash of where it is.
fn noise(x: u32, y: u32, c: u32) -> i32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(c.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h % 9) as i32 - 4
}

fn clamp(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

#[test]
fn the_pattern_is_the_same_every_time_and_spans_the_range() {
    let a = pattern(Colour::Rgb, 64, 32);
    assert_eq!(a, pattern(Colour::Rgb, 64, 32));
    assert_eq!(a.len(), 64 * 32 * 3);
    assert_eq!(pattern(Colour::Grey, 64, 32).len(), 64 * 32);
    let (least, most) = (a.iter().min().unwrap(), a.iter().max().unwrap());
    assert!(*least < 10 && *most > 245, "{least} to {most}");
    assert!((-4..=4).contains(&noise(3, 4, 5)));
    assert_eq!(pattern(Colour::Grey, 1, 1).len(), 1);
}
