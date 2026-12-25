//! GenICam's pixel formats, as the camera sends them, and how each reaches the HAL (P0.14's
//! rules for M2's drivers): packed formats unpacked into 16-bit words, BGR offered as RGB.
//!
//! A format is named in the camera's `PixelFormat` enumeration and coded in each frame by
//! its PFNC code, whose bits 16 to 23 are its bits a pixel. Two kinds of packing come:
//! PFNC's, `Mono12p`, a stream of bits from the least significant up; and GigE Vision's
//! older one, `Mono12Packed`, two pixels in three bytes, the high bits of each in a byte of
//! its own and the low bits shared. Each row starts on a byte.

use tetera_core::PixelFormat;
use tetera_core::frame::BayerPattern;

/// How a row of the camera's bytes becomes the HAL's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wire {
    /// As it is: 8 bits, 16-bit little-endian words, RGB.
    AsIs,
    /// Blue, green, red bytes, swapped to red, green, blue.
    Bgr8,
    /// Blue, green, red, alpha bytes, swapped to red, green, blue, alpha.
    Bgra8,
    /// PFNC's 10 bits packed: four pixels in five bytes, from the least significant bit.
    Lsb10,
    /// PFNC's 12 bits packed: two pixels in three bytes, from the least significant bit.
    Lsb12,
    /// GigE Vision's 10 bits packed: two pixels in three bytes, each pixel's high 8 bits
    /// in a byte, the low 2 bits of both in the middle byte's bits 0–1 and 4–5.
    Gev10,
    /// GigE Vision's 12 bits packed: two pixels in three bytes, each pixel's high 8 bits
    /// in a byte, the low 4 bits of both in the middle byte.
    Gev12,
}

/// A pixel format the camera sends, and what the HAL gets of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireFormat {
    /// Its name in the camera's `PixelFormat` enumeration.
    pub name: &'static str,
    /// Its PFNC code, as each frame says it.
    pub code: u32,
    /// What reaches the sink.
    pub format: PixelFormat,
    /// How it gets there.
    pub wire: Wire,
}

impl WireFormat {
    /// The bits a pixel takes as the camera sends it.
    pub fn bits(&self) -> u32 {
        bits_per_pixel(self.code)
    }

    /// The bytes a row of `width` pixels takes as the camera sends it, rounded up.
    pub fn row_bytes(&self, width: u32) -> usize {
        row_bytes(self.code, width)
    }

    /// Whether frames of `other` decode as frames of this one: the same bytes, the same
    /// conversion, and the same format but for its Bayer tile, which a camera may name
    /// afresh for an ROI's odd corner.
    pub fn decodes_as(&self, other: &WireFormat) -> bool {
        let tileless = |f: PixelFormat| match f {
            PixelFormat::Bayer8 { .. } => PixelFormat::Bayer8 {
                pattern: BayerPattern::Rggb,
            },
            PixelFormat::Bayer16 {
                significant_bits, ..
            } => PixelFormat::Bayer16 {
                pattern: BayerPattern::Rggb,
                significant_bits,
            },
            other => other,
        };
        self.code == other.code
            || (self.wire == other.wire
                && self.bits() == other.bits()
                && tileless(self.format) == tileless(other.format))
    }
}

/// The bits a pixel of the PFNC format `code` takes, from the code itself: 8 for `Mono8`,
/// 16 for `Mono12`, 12 for `Mono12p`, 24 for `RGB8`.
pub fn bits_per_pixel(code: u32) -> u32 {
    (code >> 16) & 0xff
}

/// The bytes a row of `width` pixels of `code` takes, rounded up to a byte.
pub fn row_bytes(code: u32, width: u32) -> usize {
    (width as usize * bits_per_pixel(code) as usize).div_ceil(8)
}

const fn mono16(bits: u8) -> PixelFormat {
    PixelFormat::Mono16 {
        significant_bits: bits,
    }
}

const fn bayer8(pattern: BayerPattern) -> PixelFormat {
    PixelFormat::Bayer8 { pattern }
}

const fn bayer16(pattern: BayerPattern, bits: u8) -> PixelFormat {
    PixelFormat::Bayer16 {
        pattern,
        significant_bits: bits,
    }
}

const fn wire(name: &'static str, code: u32, format: PixelFormat, wire: Wire) -> WireFormat {
    WireFormat {
        name,
        code,
        format,
        wire,
    }
}

use BayerPattern::{Bggr, Gbrg, Grbg, Rggb};
use Wire::{AsIs, Bgr8, Bgra8, Gev10, Gev12, Lsb10, Lsb12};

/// Every format the core takes, by its name; the names GigE Vision cameras used before
/// PFNC, such as `RGB8Packed`, beside today's. YUV, YCbCr, planar formats and those of
/// fewer than 8 bits are left out.
pub const WIRE_FORMATS: &[WireFormat] = &[
    wire("Mono8", 0x0108_0001, PixelFormat::Mono8, AsIs),
    wire("Mono10", 0x0110_0003, mono16(10), AsIs),
    wire("Mono10Packed", 0x010C_0004, mono16(10), Gev10),
    wire("Mono12", 0x0110_0005, mono16(12), AsIs),
    wire("Mono12Packed", 0x010C_0006, mono16(12), Gev12),
    wire("Mono16", 0x0110_0007, mono16(16), AsIs),
    wire("Mono14", 0x0110_0025, mono16(14), AsIs),
    wire("Mono10p", 0x010A_0046, mono16(10), Lsb10),
    wire("Mono12p", 0x010C_0047, mono16(12), Lsb12),
    wire("BayerGR8", 0x0108_0008, bayer8(Grbg), AsIs),
    wire("BayerRG8", 0x0108_0009, bayer8(Rggb), AsIs),
    wire("BayerGB8", 0x0108_000A, bayer8(Gbrg), AsIs),
    wire("BayerBG8", 0x0108_000B, bayer8(Bggr), AsIs),
    wire("BayerGR10", 0x0110_000C, bayer16(Grbg, 10), AsIs),
    wire("BayerRG10", 0x0110_000D, bayer16(Rggb, 10), AsIs),
    wire("BayerGB10", 0x0110_000E, bayer16(Gbrg, 10), AsIs),
    wire("BayerBG10", 0x0110_000F, bayer16(Bggr, 10), AsIs),
    wire("BayerGR12", 0x0110_0010, bayer16(Grbg, 12), AsIs),
    wire("BayerRG12", 0x0110_0011, bayer16(Rggb, 12), AsIs),
    wire("BayerGB12", 0x0110_0012, bayer16(Gbrg, 12), AsIs),
    wire("BayerBG12", 0x0110_0013, bayer16(Bggr, 12), AsIs),
    wire("BayerGR10Packed", 0x010C_0026, bayer16(Grbg, 10), Gev10),
    wire("BayerRG10Packed", 0x010C_0027, bayer16(Rggb, 10), Gev10),
    wire("BayerGB10Packed", 0x010C_0028, bayer16(Gbrg, 10), Gev10),
    wire("BayerBG10Packed", 0x010C_0029, bayer16(Bggr, 10), Gev10),
    wire("BayerGR12Packed", 0x010C_002A, bayer16(Grbg, 12), Gev12),
    wire("BayerRG12Packed", 0x010C_002B, bayer16(Rggb, 12), Gev12),
    wire("BayerGB12Packed", 0x010C_002C, bayer16(Gbrg, 12), Gev12),
    wire("BayerBG12Packed", 0x010C_002D, bayer16(Bggr, 12), Gev12),
    wire("BayerGR16", 0x0110_002E, bayer16(Grbg, 16), AsIs),
    wire("BayerRG16", 0x0110_002F, bayer16(Rggb, 16), AsIs),
    wire("BayerGB16", 0x0110_0030, bayer16(Gbrg, 16), AsIs),
    wire("BayerBG16", 0x0110_0031, bayer16(Bggr, 16), AsIs),
    wire("BayerBG10p", 0x010A_0052, bayer16(Bggr, 10), Lsb10),
    wire("BayerBG12p", 0x010C_0053, bayer16(Bggr, 12), Lsb12),
    wire("BayerGB10p", 0x010A_0054, bayer16(Gbrg, 10), Lsb10),
    wire("BayerGB12p", 0x010C_0055, bayer16(Gbrg, 12), Lsb12),
    wire("BayerGR10p", 0x010A_0056, bayer16(Grbg, 10), Lsb10),
    wire("BayerGR12p", 0x010C_0057, bayer16(Grbg, 12), Lsb12),
    wire("BayerRG10p", 0x010A_0058, bayer16(Rggb, 10), Lsb10),
    wire("BayerRG12p", 0x010C_0059, bayer16(Rggb, 12), Lsb12),
    wire("RGB8", 0x0218_0014, PixelFormat::Rgb8, AsIs),
    wire("RGB8Packed", 0x0218_0014, PixelFormat::Rgb8, AsIs),
    wire("BGR8", 0x0218_0015, PixelFormat::Rgb8, Bgr8),
    wire("BGR8Packed", 0x0218_0015, PixelFormat::Rgb8, Bgr8),
    wire("RGBa8", 0x0220_0016, PixelFormat::Rgba8, AsIs),
    wire("RGBA8Packed", 0x0220_0016, PixelFormat::Rgba8, AsIs),
    wire("BGRa8", 0x0220_0017, PixelFormat::Rgba8, Bgra8),
    wire("BGRA8Packed", 0x0220_0017, PixelFormat::Rgba8, Bgra8),
    wire("RGB16", 0x0230_0033, PixelFormat::Rgb16, AsIs),
];

/// The format the camera's `PixelFormat` enumeration names `name`, if the core takes it.
pub fn by_name(name: &str) -> Option<&'static WireFormat> {
    WIRE_FORMATS.iter().find(|w| w.name == name)
}

/// The format a frame codes `code`, if the core takes it.
pub fn by_code(code: u32) -> Option<&'static WireFormat> {
    WIRE_FORMATS.iter().find(|w| w.code == code)
}

/// Whether `a` should carry `format` before `b`, of two the camera sends that both give
/// it: the fewer bits on the wire, as packing is what lets a camera go faster; then RGB as
/// it comes over BGR, which needs a swap; then the PFNC name over the older one.
pub fn rather(a: &WireFormat, b: &WireFormat) -> bool {
    let rank = |w: &WireFormat| {
        let swapped = matches!(w.wire, Bgr8 | Bgra8);
        let old = w.name.ends_with("Packed") && !matches!(w.wire, Gev10 | Gev12);
        (w.bits(), swapped, old)
    };
    rank(a) < rank(b)
}

/// Converts one row of `width` pixels from the camera's bytes, `src`, at least
/// [`WireFormat::row_bytes`] of them, into the HAL's, `dst`, at least the HAL format's
/// row. Unpacked words are little-endian, the value in the low bits.
pub fn convert_row(wire: Wire, src: &[u8], dst: &mut [u8], width: u32) {
    let width = width as usize;
    fn put(dst: &mut [u8], i: usize, v: u16) {
        dst[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
    }
    match wire {
        Wire::AsIs => {
            let n = dst.len().min(src.len());
            dst[..n].copy_from_slice(&src[..n]);
        }
        Wire::Bgr8 | Wire::Bgra8 => {
            let size = if wire == Wire::Bgr8 { 3 } else { 4 };
            for (to, from) in (dst.chunks_exact_mut(size).zip(src.chunks_exact(size))).take(width) {
                to.copy_from_slice(from);
                to.swap(0, 2);
            }
        }
        Wire::Lsb12 => {
            for i in 0..width {
                let bit = i * 12;
                let (byte, shift) = (bit / 8, bit % 8);
                let low = u16::from(src[byte]);
                let high = u16::from(src.get(byte + 1).copied().unwrap_or(0));
                put(dst, i, ((low | high << 8) >> shift) & 0x0FFF);
            }
        }
        Wire::Lsb10 => {
            for i in 0..width {
                let bit = i * 10;
                let (byte, shift) = (bit / 8, bit % 8);
                let low = u16::from(src[byte]);
                let high = u16::from(src.get(byte + 1).copied().unwrap_or(0));
                put(dst, i, ((low | high << 8) >> shift) & 0x03FF);
            }
        }
        Wire::Gev12 => {
            for i in 0..width {
                let group = &src[(i / 2) * 3..];
                let shared = u16::from(group[1]);
                let v = match i % 2 {
                    0 => u16::from(group[0]) << 4 | (shared & 0x0F),
                    _ => u16::from(group[2]) << 4 | (shared >> 4),
                };
                put(dst, i, v);
            }
        }
        Wire::Gev10 => {
            for i in 0..width {
                let group = &src[(i / 2) * 3..];
                let shared = u16::from(group[1]);
                let v = match i % 2 {
                    0 => u16::from(group[0]) << 2 | (shared & 0x03),
                    _ => u16::from(group[2]) << 2 | ((shared >> 4) & 0x03),
                };
                put(dst, i, v);
            }
        }
    }
}

/// Packs one row of 16-bit `values`, as [`convert_row`] would unpack it, into the camera's
/// bytes for `wire`: the fake SDK's frames, and this module's tests. For 8-bit wires, each
/// value's low byte; for the swaps, the values are bytes already in the HAL's order.
pub fn pack_row(wire: Wire, values: &[u16], bytes_per_value: usize) -> Vec<u8> {
    match wire {
        Wire::AsIs if bytes_per_value == 2 => values.iter().flat_map(|v| v.to_le_bytes()).collect(),
        Wire::AsIs => values.iter().map(|&v| v as u8).collect(),
        Wire::Bgr8 | Wire::Bgra8 => {
            let size = if wire == Wire::Bgr8 { 3 } else { 4 };
            let mut out: Vec<u8> = values.iter().map(|&v| v as u8).collect();
            out.chunks_exact_mut(size)
                .for_each(|pixel| pixel.swap(0, 2));
            out
        }
        Wire::Lsb10 | Wire::Lsb12 => {
            let bits = if wire == Wire::Lsb10 { 10 } else { 12 };
            let mut out = vec![0u8; (values.len() * bits).div_ceil(8)];
            for (i, &v) in values.iter().enumerate() {
                let v = u32::from(v) & ((1 << bits) - 1);
                let bit = i * bits;
                let (byte, shift) = (bit / 8, bit % 8);
                let wide = v << shift;
                out[byte] |= wide as u8;
                if byte + 1 < out.len() {
                    out[byte + 1] |= (wide >> 8) as u8;
                }
                if byte + 2 < out.len() {
                    out[byte + 2] |= (wide >> 16) as u8;
                }
            }
            out
        }
        Wire::Gev10 | Wire::Gev12 => {
            let low = if wire == Wire::Gev10 { 2 } else { 4 };
            let mut out = vec![0u8; values.len().div_ceil(2) * 3];
            for (i, &v) in values.iter().enumerate() {
                let group = &mut out[(i / 2) * 3..];
                let (high, rest) = ((v >> low) as u8, (v & ((1 << low) - 1)) as u8);
                if i % 2 == 0 {
                    group[0] = high;
                    group[1] |= rest;
                } else {
                    group[2] = high;
                    group[1] |= rest << 4;
                }
            }
            // Both take 12 bits a pixel on the wire, as their codes say: a lone last pixel
            // takes the first two bytes of its group.
            out.truncate((values.len() * 12).div_ceil(8));
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpacked(wire: Wire, src: &[u8], width: u32) -> Vec<u16> {
        let mut dst = vec![0u8; width as usize * 2];
        convert_row(wire, src, &mut dst, width);
        let (words, _) = dst.as_chunks::<2>();
        words.iter().map(|w| u16::from_le_bytes(*w)).collect()
    }

    #[test]
    fn a_pixel_takes_the_bits_its_code_says() {
        // Mono8, Mono12, BayerRG8, BayerRG12, RGB8, BGRa8, Mono12p (the spike's cases).
        let codes = [
            (0x0108_0001, 8),
            (0x0110_0005, 16),
            (0x0108_0009, 8),
            (0x0110_0011, 16),
            (0x0218_0014, 24),
            (0x0220_0017, 32),
            (0x010C_0047, 12),
        ];
        for (code, bits) in codes {
            assert_eq!(bits_per_pixel(code), bits, "{code:#x}");
        }
        assert_eq!(row_bytes(0x010C_0047, 5), 8);
        assert_eq!(row_bytes(0x0218_0014, 4), 12);
        for w in WIRE_FORMATS {
            let bits = w.format.bytes_per_pixel() as u32 * 8;
            assert!(w.bits() <= bits, "{} fits its HAL format", w.name);
            assert_eq!(by_code(w.code).map(|c| c.code), Some(w.code));
            assert_eq!(by_name(w.name), Some(w));
        }
        assert!(by_name("YUV422_8").is_none() && by_code(0x0210_0032).is_none());
    }

    #[test]
    fn pfncs_packing_runs_from_the_least_significant_bit() {
        // 0xABC and 0x123 in 12p: B0 = P0[7:0], B1 = P0[11:8] | P1[3:0] << 4, B2 = P1[11:4].
        assert_eq!(unpacked(Lsb12, &[0xBC, 0x3A, 0x12], 2), [0xABC, 0x123]);
        assert_eq!(pack_row(Lsb12, &[0xABC, 0x123], 2), [0xBC, 0x3A, 0x12]);
        // 0x3FF, 0x001, 0x2AA and 0x155 in 10p: four pixels in five bytes.
        let values = [0x3FF, 0x001, 0x2AA, 0x155];
        let packed = [0xFF, 0x07, 0xA0, 0x6A, 0x55];
        assert_eq!(pack_row(Lsb10, &values, 2), packed);
        assert_eq!(unpacked(Lsb10, &packed, 4), values);
    }

    #[test]
    fn gige_visions_packing_keeps_each_pixels_high_bits_in_a_byte() {
        // 0xABC and 0x123 in Mono12Packed: B0 = P0[11:4], B1 = P0[3:0] | P1[3:0] << 4,
        // B2 = P1[11:4].
        assert_eq!(unpacked(Gev12, &[0xAB, 0x3C, 0x12], 2), [0xABC, 0x123]);
        assert_eq!(pack_row(Gev12, &[0xABC, 0x123], 2), [0xAB, 0x3C, 0x12]);
        // 0x3FE and 0x101 in Mono10Packed: B0 = P0[9:2], B1 = P0[1:0] | P1[1:0] << 4,
        // B2 = P1[9:2].
        assert_eq!(unpacked(Gev10, &[0xFF, 0x12, 0x40], 2), [0x3FE, 0x101]);
        assert_eq!(pack_row(Gev10, &[0x3FE, 0x101], 2), [0xFF, 0x12, 0x40]);
        // An odd width ends on a whole group's first pixel.
        assert_eq!(unpacked(Gev12, &[0xAB, 0x0C], 1), [0xABC]);
    }

    #[test]
    fn every_packing_unpacks_what_it_packed_at_any_width() {
        // GigE Vision's 10-bit packing takes 12 bits a pixel, two bits of each unused.
        let packings = [
            (Lsb10, 10, 10),
            (Lsb12, 12, 12),
            (Gev10, 10, 12),
            (Gev12, 12, 12),
        ];
        for (wire, bits, wire_bits) in packings {
            for width in 1..=9u32 {
                let values: Vec<u16> = (0..width)
                    .map(|i| ((i * 737 + 11) % (1 << bits)) as u16)
                    .collect();
                let packed = pack_row(wire, &values, 2);
                assert_eq!(packed.len(), (width as usize * wire_bits).div_ceil(8));
                assert_eq!(unpacked(wire, &packed, width), values, "{wire:?} × {width}");
            }
        }
    }

    #[test]
    fn bgr_is_given_as_rgb_and_the_rest_as_it_comes() {
        let mut dst = [0u8; 6];
        convert_row(Bgr8, &[1, 2, 3, 4, 5, 6], &mut dst, 2);
        assert_eq!(dst, [3, 2, 1, 6, 5, 4]);
        let mut dst = [0u8; 4];
        convert_row(Bgra8, &[1, 2, 3, 9], &mut dst, 1);
        assert_eq!(dst, [3, 2, 1, 9]);
        assert_eq!(pack_row(Bgr8, &[3, 2, 1], 1), [1, 2, 3]);
        let mut dst = [0u8; 4];
        convert_row(AsIs, &[1, 2, 3, 4, 5], &mut dst, 2);
        assert_eq!(dst, [1, 2, 3, 4], "a row's padding stays behind");
        assert_eq!(pack_row(AsIs, &[0x1234], 2), [0x34, 0x12]);
    }

    #[test]
    fn the_packed_rgb_and_pfnc_formats_come_first() {
        let name = |n| *by_name(n).unwrap();
        assert!(rather(&name("Mono12p"), &name("Mono12")));
        assert!(rather(&name("Mono12Packed"), &name("Mono12")));
        assert!(rather(&name("RGB8"), &name("BGR8")));
        assert!(rather(&name("RGB8"), &name("RGB8Packed")));
        assert!(!rather(&name("BGR8"), &name("RGB8Packed")));
        assert!(
            name("BayerRG8").decodes_as(&name("BayerGR8")),
            "an odd corner"
        );
        assert!(!name("Mono12p").decodes_as(&name("Mono12")));
        assert!(name("BGR8Packed").decodes_as(&name("BGR8")));
    }
}
