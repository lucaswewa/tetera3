//! Encoding, through one compressor per thread.

use crate::options::Options;
use crate::pixels::{Colour, Pixels};
use std::cell::RefCell;
use tetera_core::{Error, Result};
use turbojpeg::{Compressor, Image, PixelFormat, Subsamp};

thread_local! {
    /// This thread's compressor: made at its first image, kept for the images after it,
    /// and dropped when the thread ends, or after an image it failed.
    static COMPRESSOR: RefCell<Option<Compressor>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many compressors this thread has made.
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many compressors this thread has made.
#[cfg(test)]
pub(crate) fn made_here() -> usize {
    MADE.with(std::cell::Cell::get)
}

/// `pixels` as a JPEG file, at `options`: baseline JPEG in JFIF, with Huffman tables of
/// its own, as browsers read it and an MJPEG stream carries it.
///
/// - **A grey image** is encoded grey, whatever the subsampling. **An RGB image** at
///   [`Subsampling::Grey`](crate::Subsampling::Grey) is encoded as its brightness alone.
/// - **The compressor** is this thread's: made at the thread's first image and kept for
///   every image after it, so a stream encoded on one thread, or on a pool's threads,
///   makes one a thread. A thread that is ending, once its compressor has been dropped,
///   makes one for that image alone.
/// - **An image libjpeg-turbo fails** is an internal error, and the compressor that failed
///   it is dropped, so the thread's next image starts on a new one.
///
/// ```
/// use tetera_jpeg::{Options, Pixels, Subsampling};
///
/// let grey = vec![128u8; 16 * 8];
/// let jpeg = tetera_jpeg::encode(Pixels::grey(&grey, 16, 8, 16)?, Options::default())?;
/// assert_eq!((&jpeg[..2], &jpeg[jpeg.len() - 2..]), (&[0xFF, 0xD8][..], &[0xFF, 0xD9][..]));
/// assert!(tetera_jpeg::encode(Pixels::grey(&grey, 16, 8, 16)?, Options { quality: 0, ..Options::default() }).is_err());
/// # Ok::<(), tetera_core::Error>(())
/// ```
pub fn encode(pixels: Pixels<'_>, options: Options) -> Result<Vec<u8>> {
    options.check()?;
    match COMPRESSOR.try_with(|kept| compress(&mut kept.borrow_mut(), pixels, options)) {
        Ok(jpeg) => jpeg,
        // The thread is ending, and its compressor has been dropped.
        Err(_) => compress(&mut None, pixels, options),
    }
}

/// `pixels` encoded by the compressor `kept`, made first if there is none, and kept again
/// unless it failed.
fn compress(
    kept: &mut Option<Compressor>,
    pixels: Pixels<'_>,
    options: Options,
) -> Result<Vec<u8>> {
    let mut compressor = match kept.take() {
        Some(compressor) => compressor,
        None => make()?,
    };
    let jpeg = compress_with(&mut compressor, pixels, options);
    if jpeg.is_ok() {
        *kept = Some(compressor);
    }
    jpeg
}

fn make() -> Result<Compressor> {
    #[cfg(test)]
    MADE.with(|made| made.set(made.get() + 1));
    Compressor::new().map_err(|e| failed("start a compressor", e))
}

fn compress_with(
    compressor: &mut Compressor,
    pixels: Pixels<'_>,
    options: Options,
) -> Result<Vec<u8>> {
    let (format, subsampling) = match pixels.colour() {
        Colour::Rgb => (PixelFormat::RGB, options.subsampling.turbo()),
        Colour::Grey => (PixelFormat::GRAY, Subsamp::Gray),
    };
    compressor
        .set_quality(i32::from(options.quality))
        .map_err(|e| failed("set the quality", e))?;
    compressor
        .set_subsamp(subsampling)
        .map_err(|e| failed("set the subsampling", e))?;
    // `Pixels` checked that the samples reach the last row's last pixel, which
    // `compress_to_vec` asserts.
    let image = Image {
        pixels: pixels.samples(),
        width: pixels.width() as usize,
        pitch: pixels.stride(),
        height: pixels.height() as usize,
        format,
    };
    compressor
        .compress_to_vec(image)
        .map_err(|e| failed("compress", e))
}

fn failed(what: &str, e: turbojpeg::Error) -> Error {
    Error::internal(format!("libjpeg-turbo couldn't {what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{decode, psnr};
    use crate::options::Subsampling;
    use crate::testing::pattern;
    use std::sync::mpsc;
    use std::thread;
    use tetera_core::ErrorKind;
    use tetera_core::frame::{FrameLayout, FramePool, HostAllocator, PixelFormat as Format};

    /// The live stream's view, as P1.14's preview recipe makes it.
    const VIEW: (u32, u32) = (1920, 1280);
    /// The decibels a frame keeps at the default options, at least. The test pattern keeps
    /// 30.2 at 1920 × 1280 and at the full frame: its squares' hard edges in colour cost
    /// the most, in 4:2:0. A specimen keeps more (the example's table, in the notes).
    const BOUND: f64 = 29.0;

    fn rgb(width: u32, height: u32) -> Vec<u8> {
        pattern(Colour::Rgb, width, height)
    }

    fn packed(samples: &[u8], width: u32, height: u32) -> Pixels<'_> {
        Pixels::rgb(samples, width, height, width as usize * 3).unwrap()
    }

    /// What `f` gives on a thread of its own, and how many compressors that thread made.
    fn on_a_thread<T: Send>(f: impl FnOnce() -> T + Send) -> (T, usize) {
        thread::scope(|s| s.spawn(move || (f(), made_here())).join().unwrap())
    }

    #[test]
    fn a_view_comes_back_within_the_bound_at_the_defaults_and_closer_at_a_higher_quality() {
        let (width, height) = VIEW;
        let samples = rgb(width, height);
        let image = packed(&samples, width, height);
        let at = |quality, subsampling| {
            encode(image, Options::new(quality, subsampling).unwrap()).unwrap()
        };
        let back = |jpeg: &[u8]| decode(jpeg, samples.len()).unwrap();

        let stream = encode(image, Options::default()).unwrap();
        assert_eq!(&stream[..3], [0xFF, 0xD8, 0xFF], "a JPEG's start");
        assert_eq!(&stream[stream.len() - 2..], [0xFF, 0xD9], "and its end");
        let decoded = back(&stream);
        assert_eq!(
            (decoded.width(), decoded.height(), decoded.colour()),
            (width, height, Colour::Rgb)
        );
        let kept = psnr(image, decoded.pixels()).unwrap();
        assert!(kept >= BOUND, "{kept:.2} dB at the defaults");

        let low = at(30, Subsampling::S420);
        let high = at(95, Subsampling::S444);
        let (low_db, high_db) = (
            psnr(image, back(&low).pixels()).unwrap(),
            psnr(image, back(&high).pixels()).unwrap(),
        );
        assert!(
            low_db < kept && kept < high_db,
            "{low_db:.2} dB at 30, {kept:.2} at 80, {high_db:.2} at 95 in 4:4:4"
        );
        assert!(
            low.len() < stream.len() && stream.len() < high.len(),
            "{} bytes at 30, {} at 80, {} at 95 in 4:4:4",
            low.len(),
            stream.len(),
            high.len()
        );
    }

    #[test]
    fn a_full_frame_comes_back_within_the_bound_at_the_defaults() {
        // The MIChrome 20's full frame, as a capture's preview encodes it.
        let (width, height) = (5472, 3648);
        let samples = rgb(width, height);
        let image = packed(&samples, width, height);
        let jpeg = encode(image, Options::default()).unwrap();
        let decoded = decode(&jpeg, samples.len()).unwrap();
        let kept = psnr(image, decoded.pixels()).unwrap();
        assert!(kept >= BOUND, "{kept:.2} dB");
    }

    #[test]
    fn each_subsampling_and_quality_is_the_one_written() {
        let samples = rgb(64, 48);
        let image = packed(&samples, 64, 48);
        for (subsampling, written) in [
            (Subsampling::S444, Subsamp::None),
            (Subsampling::S422, Subsamp::Sub2x1),
            (Subsampling::S420, Subsamp::Sub2x2),
            (Subsampling::Grey, Subsamp::Gray),
        ] {
            let jpeg = encode(image, Options::new(85, subsampling).unwrap()).unwrap();
            let header = turbojpeg::read_header(&jpeg).unwrap();
            assert_eq!(header.subsamp, written, "{subsampling}");
            assert_eq!((header.width, header.height), (64, 48));
            // The same file as libjpeg-turbo's one-shot call writes, with a compressor of
            // its own, at each quality.
            for quality in [1, 30, 80, 100] {
                let jpeg = encode(image, Options::new(quality, subsampling).unwrap()).unwrap();
                let alone = Image {
                    pixels: &samples[..],
                    width: 64,
                    pitch: 64 * 3,
                    height: 48,
                    format: PixelFormat::RGB,
                };
                let expected = turbojpeg::compress(alone, i32::from(quality), written).unwrap();
                assert!(jpeg[..] == expected[..], "{subsampling} at {quality}");
            }
        }
    }

    #[test]
    fn grey_is_encoded_grey_whatever_the_subsampling_and_rgb_can_be_made_grey() {
        let (width, height) = (40, 24);
        let grey = pattern(Colour::Grey, width, height);
        let image = Pixels::grey(&grey, width, height, width as usize).unwrap();
        for subsampling in Subsampling::ALL {
            let jpeg = encode(image, Options::new(95, subsampling).unwrap()).unwrap();
            let header = turbojpeg::read_header(&jpeg).unwrap();
            assert_eq!(header.subsamp, Subsamp::Gray, "{subsampling}");
            let back = decode(&jpeg, grey.len()).unwrap();
            assert_eq!(back.colour(), Colour::Grey);
            assert!(psnr(image, back.pixels()).unwrap() > 38.0);
        }
        // RGB made grey: one channel, of the brightness.
        let flat = [200u8, 100, 50].repeat(16 * 16);
        let jpeg = encode(
            packed(&flat, 16, 16),
            Options::new(100, Subsampling::Grey).unwrap(),
        )
        .unwrap();
        let back = decode(&jpeg, 16 * 16).unwrap();
        assert_eq!(back.colour(), Colour::Grey);
        // Rec. 601's luma, as JPEG's YCbCr has it: 0.299 R + 0.587 G + 0.114 B.
        let luma = 0.299 * 200.0 + 0.587 * 100.0 + 0.114 * 50.0;
        assert!(
            back.samples()
                .iter()
                .all(|&v| (f64::from(v) - luma).abs() <= 1.0),
            "{luma:.1}: {:?}",
            &back.samples()[..4]
        );
    }

    #[test]
    fn padded_rows_and_regions_encode_as_their_packed_copies() {
        let (width, height) = (37, 21);
        let samples = rgb(width, height);
        let options = Options::default();
        let expected = encode(packed(&samples, width, height), options).unwrap();

        // In a frame, its rows padded to 64 bytes.
        let layout = FrameLayout::new(Format::Rgb8, width, height).unwrap();
        assert!(layout.stride > width as usize * 3);
        let mut frame = FramePool::new(layout, 1, &HostAllocator)
            .unwrap()
            .take()
            .unwrap();
        for (y, row) in samples.chunks(width as usize * 3).enumerate() {
            frame.row_mut(0, y as u32).copy_from_slice(row);
            let padding =
                &mut frame.data_mut()[y * layout.stride + row.len()..(y + 1) * layout.stride];
            padding.fill(0xA5);
        }
        let frame = frame.freeze();
        assert_eq!(
            encode(Pixels::of(&frame).unwrap(), options).unwrap(),
            expected
        );

        // As a region of a larger image, kept at that image's stride.
        let (big_width, x, y) = (50u32, 9usize, 4usize);
        let big_stride = big_width as usize * 3;
        let mut big = vec![0x5Au8; big_stride * (height as usize + 7)];
        for (row, source) in samples.chunks(width as usize * 3).enumerate() {
            let start = (y + row) * big_stride + x * 3;
            big[start..start + source.len()].copy_from_slice(source);
        }
        let region =
            Pixels::rgb(&big[y * big_stride + x * 3..], width, height, big_stride).unwrap();
        assert_eq!(encode(region, options).unwrap(), expected);
    }

    #[test]
    fn a_thread_makes_one_compressor_and_reuses_it_for_every_image() {
        let small = rgb(48, 32);
        let large = rgb(320, 200);
        let grey = pattern(Colour::Grey, 64, 64);
        let ((first, again), made) = on_a_thread(|| {
            let first = encode(packed(&small, 48, 32), Options::default()).unwrap();
            // A larger image, another quality, then grey, then the first again.
            encode(
                packed(&large, 320, 200),
                Options::new(95, Subsampling::S444).unwrap(),
            )
            .unwrap();
            encode(
                Pixels::grey(&grey, 64, 64, 64).unwrap(),
                Options::new(50, Subsampling::S422).unwrap(),
            )
            .unwrap();
            let again = encode(packed(&small, 48, 32), Options::default()).unwrap();
            (first, again)
        });
        assert_eq!(made, 1, "one compressor for four images");
        assert_eq!(
            first, again,
            "nothing of one image's options is kept for the next"
        );

        // Threads at once: a compressor each, and the same files.
        let files: Vec<(Vec<u8>, usize)> = thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let mut jpeg = Vec::new();
                        for _ in 0..3 {
                            jpeg = encode(packed(&small, 48, 32), Options::default()).unwrap();
                        }
                        (jpeg, made_here())
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        for (jpeg, made) in files {
            assert_eq!((made, &jpeg), (1, &first));
        }
    }

    #[test]
    fn a_compressor_that_fails_an_image_is_dropped_and_the_next_image_makes_another() {
        let small = rgb(16, 16);
        // One pixel wider than a JPEG holds, made past `Pixels`' own check, so that it is
        // libjpeg-turbo that refuses it.
        let wide = vec![0u8; 65_501];
        let too_wide = Pixels::packed(Colour::Grey, &wide, 65_501, 1);
        let (outcome, made) = on_a_thread(|| {
            encode(packed(&small, 16, 16), Options::default()).unwrap();
            let refused = COMPRESSOR
                .with(|kept| compress(&mut kept.borrow_mut(), too_wide, Options::default()))
                .unwrap_err();
            let dropped = COMPRESSOR.with(|kept| kept.borrow().is_none());
            let made_by_then = made_here();
            let after = encode(packed(&small, 16, 16), Options::default());
            (refused, dropped, made_by_then, after.is_ok())
        });
        let (refused, dropped, made_by_then, after) = outcome;
        assert_eq!(refused.kind(), ErrorKind::Internal);
        assert!(
            refused
                .to_string()
                .starts_with("libjpeg-turbo couldn't compress: ")
                && refused.to_string().contains("65500"),
            "{refused}"
        );
        assert!(dropped, "the compressor that failed is dropped");
        assert_eq!((made_by_then, made, after), (1, 2, true));

        // The widest a JPEG holds encodes.
        let widest = Pixels::grey(&wide[..65_500], 65_500, 1, 65_500).unwrap();
        assert!(encode(widest, Options::default()).is_ok());
    }

    #[test]
    fn a_thread_that_is_ending_encodes_with_a_compressor_for_that_image() {
        /// Encodes once its thread's other thread-locals have gone, and says how.
        struct AtTheEnd(mpsc::Sender<(bool, Result<Vec<u8>>, usize)>);

        impl Drop for AtTheEnd {
            fn drop(&mut self) {
                let gone = COMPRESSOR.try_with(|_| ()).is_err();
                let grey = [7u8; 64];
                let jpeg = encode(Pixels::grey(&grey, 8, 8, 8).unwrap(), Options::default());
                let _ = self.0.send((gone, jpeg, made_here()));
            }
        }

        thread_local! {
            static AT_THE_END: RefCell<Option<AtTheEnd>> = const { RefCell::new(None) };
        }

        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            // Registered first, so dropped after the compressor, which is registered at the
            // first image: a thread's locals are dropped last made, first dropped.
            AT_THE_END.with(|at| *at.borrow_mut() = Some(AtTheEnd(send)));
            let grey = [9u8; 64];
            encode(Pixels::grey(&grey, 8, 8, 8).unwrap(), Options::default()).unwrap();
        })
        .join()
        .unwrap();
        let (gone, jpeg, made) = receive.recv().unwrap();
        assert!(gone, "the thread's compressor had been dropped");
        let jpeg = jpeg.unwrap();
        assert_eq!(decode(&jpeg, 64).unwrap().samples(), &[7u8; 64][..]);
        assert_eq!(made, 2, "one for the thread, then one for the last image");
    }

    #[test]
    fn a_bad_quality_is_refused_before_any_compressor_is_made() {
        let grey = [0u8; 4];
        let (e, made) = on_a_thread(|| {
            let options = Options {
                quality: 101,
                ..Options::default()
            };
            encode(Pixels::grey(&grey, 2, 2, 2).unwrap(), options).unwrap_err()
        });
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(e.to_string(), "a JPEG's quality is 1 to 100, not 101");
        assert_eq!(made, 0);
    }
}
