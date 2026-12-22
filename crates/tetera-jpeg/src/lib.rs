//! JPEG encoding of 8-bit RGB and grey through libjpeg-turbo, with its SIMD code
//! (ADR-0018): at a quality and a chroma subsampling, with one compressor per thread, made
//! at the thread's first image and reused for every image after it.
//!
//! - [`Pixels`]: the image to encode, borrowed, its rows a stride apart, so a frame
//!   ([`Pixels::of`]), or a region of one, encodes without a copy;
//! - [`Options`]: the quality and the [`Subsampling`], by default the live stream's,
//!   quality 80 in 4:2:0. It reads from JSON as a node's parameters do;
//! - [`encode`]: the image as a JPEG file, through this thread's compressor;
//! - [`decode`] and [`psnr`]: a JPEG read back, and how close it came, for tests and
//!   checks rather than the live path.
//!
//! ```
//! use tetera_jpeg::{Options, Pixels};
//!
//! // A 64 × 48 image of RGB, its rows packed: more red to the right, more green down.
//! let rgb: Vec<u8> = (0..48u32)
//!     .flat_map(|y| (0..64u32).flat_map(move |x| [(x * 4) as u8, (y * 5) as u8, 128]))
//!     .collect();
//! let image = Pixels::rgb(&rgb, 64, 48, 64 * 3)?;
//! let jpeg = tetera_jpeg::encode(image, Options::default())?;
//! let back = tetera_jpeg::decode(&jpeg, rgb.len())?;
//! assert!(tetera_jpeg::psnr(image, back.pixels())? > 30.0);
//! # Ok::<(), tetera_core::Error>(())
//! ```
//!
//! **Building it** builds libjpeg-turbo from source, which needs CMake (Visual Studio's,
//! named by `CMAKE`) and NASM on the path. libjpeg-turbo is based in part on the work of the
//! Independent JPEG Group; its licences are in `THIRD_PARTY_NOTICES.md`.
//!
//! It has no entry point: the stock nodes and the capture workflow use it for their own
//! work (plan §4.2).

mod check;
mod encode;
mod options;
mod pixels;
#[cfg(test)]
mod testing;

pub use check::{Decoded, decode, psnr};
pub use encode::encode;
pub use options::{Options, Subsampling};
pub use pixels::{Colour, MOST_PIXELS, Pixels};
