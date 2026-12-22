//! Reading a JPEG back, and how close it came: for tests and checks, not the live path.

use crate::pixels::{Colour, Pixels};
use std::fmt;
use tetera_core::{Error, Result};
use turbojpeg::{Colorspace, Decompressor, Image, PixelFormat};

/// A JPEG decoded: its pixels, packed, each row's straight after the one above.
#[derive(Clone, PartialEq, Eq)]
pub struct Decoded {
    width: u32,
    height: u32,
    colour: Colour,
    samples: Vec<u8>,
}

impl Decoded {
    /// Pixels across.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Pixels down.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// What its pixels hold.
    pub fn colour(&self) -> Colour {
        self.colour
    }

    /// Its samples, a row of `width` pixels after another.
    pub fn samples(&self) -> &[u8] {
        &self.samples
    }

    /// Its samples, kept.
    pub fn into_samples(self) -> Vec<u8> {
        self.samples
    }

    /// Its pixels, to compare, or to encode again.
    pub fn pixels(&self) -> Pixels<'_> {
        Pixels::packed(self.colour, &self.samples, self.width, self.height)
    }
}

impl fmt::Debug for Decoded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Decoded({} × {} of {})",
            self.width, self.height, self.colour
        )
    }
}

/// `jpeg` decoded as it was made: grey when it holds grey, else RGB.
///
/// A file that libjpeg-turbo doesn't read in full, without a warning, is refused, and so is
/// one whose pixels would take more than `most` bytes, before any is decoded: a header of a
/// few bytes can claim 65,500 × 65,500 pixels.
pub fn decode(jpeg: &[u8], most: usize) -> Result<Decoded> {
    let refused = |e: turbojpeg::Error| {
        Error::invalid_argument(format!("not a JPEG that libjpeg-turbo reads: {e}"))
    };
    let mut decompressor = Decompressor::new().map_err(|e| {
        Error::internal(format!("libjpeg-turbo couldn't start a decompressor: {e}"))
    })?;
    let header = decompressor.read_header(jpeg).map_err(refused)?;
    let (format, colour) = match header.colorspace {
        Colorspace::Gray => (PixelFormat::GRAY, Colour::Grey),
        _ => (PixelFormat::RGB, Colour::Rgb),
    };
    let pitch = header.width * colour.bytes();
    let bytes = pitch.checked_mul(header.height);
    if bytes.is_none_or(|bytes| bytes > most) {
        return Err(Error::invalid_argument(format!(
            "a JPEG of {} × {} pixels of {colour} takes more than {most} bytes",
            header.width, header.height
        )));
    }
    let mut samples = vec![0; pitch * header.height];
    let image = Image {
        pixels: &mut samples[..],
        width: header.width,
        pitch,
        height: header.height,
        format,
    };
    decompressor.decompress(jpeg, image).map_err(refused)?;
    // libjpeg reads no more than 65,500 pixels each way.
    Ok(Decoded {
        width: header.width as u32,
        height: header.height as u32,
        colour,
        samples,
    })
}

/// The peak signal-to-noise ratio of `b` against `a`, in decibels: how close `b` came,
/// over every sample of two images of one size and colour, against a peak of 255. Two
/// images the same are infinitely close.
///
/// ```
/// use tetera_jpeg::{Pixels, psnr};
///
/// let a = [100u8; 12];
/// let mut b = a;
/// assert_eq!(psnr(Pixels::grey(&a, 4, 3, 4)?, Pixels::grey(&b, 4, 3, 4)?)?, f64::INFINITY);
/// b[0] = 110;
/// // One sample of twelve off by 10: a mean squared error of 100 / 12.
/// let db = psnr(Pixels::grey(&a, 4, 3, 4)?, Pixels::grey(&b, 4, 3, 4)?)?;
/// assert!((db - 10.0 * (255.0f64 * 255.0 * 12.0 / 100.0).log10()).abs() < 1e-9);
/// # Ok::<(), tetera_core::Error>(())
/// ```
pub fn psnr(a: Pixels<'_>, b: Pixels<'_>) -> Result<f64> {
    let shape = |p: &Pixels<'_>| (p.width(), p.height(), p.colour());
    if shape(&a) != shape(&b) {
        return Err(Error::invalid_argument(format!(
            "PSNR compares two images of one size and colour, not {a:?} and {b:?}"
        )));
    }
    let squares: u64 = a
        .rows()
        .zip(b.rows())
        .flat_map(|(x, y)| x.iter().zip(y))
        .map(|(&x, &y)| u64::from(x.abs_diff(y)).pow(2))
        .sum();
    if squares == 0 {
        return Ok(f64::INFINITY);
    }
    let samples = a.width() as f64 * a.height() as f64 * a.colour().bytes() as f64;
    let mean = squares as f64 / samples;
    Ok(10.0 * (255.0 * 255.0 / mean).log10())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::encode;
    use crate::options::{Options, Subsampling};
    use crate::testing::pattern;
    use tetera_core::ErrorKind;

    fn refused(r: Result<Decoded>) -> String {
        let e = r.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        e.to_string()
    }

    #[test]
    fn a_jpeg_decodes_as_it_was_made_grey_or_colour() {
        let grey = pattern(Colour::Grey, 16, 8);
        let jpeg = encode(
            Pixels::grey(&grey, 16, 8, 16).unwrap(),
            Options::new(95, Subsampling::S444).unwrap(),
        )
        .unwrap();
        let back = decode(&jpeg, 128).unwrap();
        assert_eq!(
            (back.width(), back.height(), back.colour()),
            (16, 8, Colour::Grey)
        );
        assert_eq!(format!("{back:?}"), "Decoded(16 × 8 of grey)");
        assert!(
            back.samples()
                .iter()
                .zip(&grey)
                .all(|(a, b)| a.abs_diff(*b) <= 6)
        );

        let rgb = pattern(Colour::Rgb, 32, 16);
        let image = Pixels::rgb(&rgb, 32, 16, 96).unwrap();
        let jpeg = encode(image, Options::new(100, Subsampling::S444).unwrap()).unwrap();
        let back = decode(&jpeg, 32 * 16 * 3).unwrap();
        assert_eq!(back.colour(), Colour::Rgb);
        assert_eq!(back.pixels().stride(), 96, "packed");
        assert!(psnr(image, back.pixels()).unwrap() > 40.0);
        let again = encode(back.pixels(), Options::default()).unwrap();
        assert_eq!(
            decode(&again, usize::MAX).unwrap().width(),
            32,
            "it encodes again"
        );
        assert_eq!(back.clone().into_samples().len(), 32 * 16 * 3);
    }

    #[test]
    fn a_file_too_large_or_not_a_jpeg_is_refused_before_it_is_decoded() {
        let rgb = pattern(Colour::Rgb, 32, 16);
        let jpeg = encode(Pixels::rgb(&rgb, 32, 16, 96).unwrap(), Options::default()).unwrap();
        assert!(decode(&jpeg, 32 * 16 * 3).is_ok(), "exactly its pixels");
        assert_eq!(
            refused(decode(&jpeg, 32 * 16 * 3 - 1)),
            "a JPEG of 32 × 16 pixels of RGB takes more than 1535 bytes"
        );
        // A header claiming 65,500 × 65,500 pixels, refused in a few bytes.
        let mut claims = jpeg.clone();
        let frame = claims.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        claims[frame + 5..frame + 9].copy_from_slice(&[0xFF, 0xDC, 0xFF, 0xDC]);
        assert_eq!(
            refused(decode(&claims, 1 << 30)),
            "a JPEG of 65500 × 65500 pixels of RGB takes more than 1073741824 bytes"
        );
        for bad in [
            &[][..],
            &[0xFF, 0xD8, 0, 1, 2][..],
            &jpeg[..jpeg.len() / 2],
            b"GIF89a",
        ] {
            let message = refused(decode(bad, 1 << 20));
            assert!(
                message.starts_with("not a JPEG that libjpeg-turbo reads: "),
                "{message}"
            );
        }
    }

    #[test]
    fn psnr_measures_the_mean_squared_error_and_compares_like_with_like() {
        let a = [10u8, 20, 30, 40, 50, 60];
        let mut b = a;
        b[5] = 63;
        fn at(s: &[u8]) -> Pixels<'_> {
            Pixels::rgb(s, 2, 1, 6).unwrap()
        }
        let db = psnr(at(&a), at(&b)).unwrap();
        let expected = 10.0 * (255.0f64.powi(2) / (9.0 / 6.0)).log10();
        assert!((db - expected).abs() < 1e-9, "{db} against {expected}");
        assert_eq!(psnr(at(&a), at(&a)).unwrap(), f64::INFINITY);
        // Through the stride: the padding isn't compared.
        let padded = [10u8, 20, 30, 99, 40, 50, 63, 99];
        let shown = Pixels::grey(&padded, 3, 2, 4).unwrap();
        let packed = Pixels::grey(&[10, 20, 30, 40, 50, 60], 3, 2, 3).unwrap();
        let expected = 10.0 * (255.0f64.powi(2) / (9.0 / 6.0)).log10();
        assert!((psnr(packed, shown).unwrap() - expected).abs() < 1e-9);
        let e = psnr(at(&a), Pixels::grey(&a, 6, 1, 6).unwrap()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            e.to_string(),
            "PSNR compares two images of one size and colour, not Pixels(2 × 1 of RGB, \
             stride 6) and Pixels(6 × 1 of grey, stride 6)"
        );
        assert!(psnr(at(&a), Pixels::rgb(&[0; 6], 1, 2, 3).unwrap()).is_err());
    }
}
