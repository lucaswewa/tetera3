//! A dataset's image (ADR-0019): its frames in OME-Zarr v3, with OME-NGFF 0.5's metadata. One
//! array, `0`, of axes `t`, `c`, `y` and `x`: each frame a chunk of its own, along `t` in the
//! order it was written, whatever its place in the dataset, compressed with zstd. A raw mosaic
//! is kept as the camera gave it, one channel, its pattern and bits in the attributes
//! `tetera`; RGB is three channels on `c`, made planes as it is written and interleaved again
//! as it is read.
//!
//! The array's length grows as frames come, doubling, so that its metadata is seldom
//! rewritten, and is cut to the frames written when the dataset ends. Its metadata is
//! replaced whole, never written in place, so that a reader meanwhile reads it whole.

use crate::folder::replace;
use crate::layout::io;
use serde_json::{Map, Value, json};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_core::{Error, Result, Um};
use tetera_data_api::{DatasetSpec, FrameShape};
use zarrs::array::codec::ZstdCodec;
use zarrs::array::{Array, ArrayBuilder, CodecOptions, FillValue};
use zarrs::filesystem::FilesystemStore;
use zarrs::group::GroupBuilder;

/// zstd's level for the frames: fast, and still a good ratio on raw frames (Tetera's).
pub(crate) const ZSTD_LEVEL: i32 = 3;
/// The array's path in the image.
const ARRAY: &str = "/0";
/// The array's axes.
pub(crate) const AXES: [&str; 4] = ["t", "c", "y", "x"];

fn zarr(e: impl Display, what: impl Display) -> Error {
    Error::internal(format!("{what}: OME-Zarr: {e}"))
}

/// OME-NGFF 0.5's metadata for `spec`'s image, of one scale: time's 1, as frames come when they
/// come; space's a pixel's side, in micrometres, if it is known, else 1, of no unit.
pub(crate) fn ngff(spec: &DatasetSpec) -> Value {
    let pixel = spec.pixel_size.map(|Um(side)| side);
    let space = |name: &str| match pixel {
        Some(_) => json!({"name": name, "type": "space", "unit": "micrometer"}),
        None => json!({"name": name, "type": "space"}),
    };
    let side = pixel.unwrap_or(1.0);
    json!({
        "version": "0.5",
        "multiscales": [{
            "name": spec.name,
            "axes": [
                {"name": "t", "type": "time"},
                {"name": "c", "type": "channel"},
                space("y"),
                space("x"),
            ],
            "datasets": [{
                "path": "0",
                "coordinateTransformations": [{
                    "type": "scale",
                    "scale": [1.0, 1.0, side, side],
                }],
            }],
        }],
    })
}

/// What the store records of the frames beside OME-NGFF: their pixel format, a raw mosaic's
/// pattern and bits among it, and their size, as `tetera-data-api`'s [`FrameShape`] has them.
pub(crate) fn tetera(shape: FrameShape) -> Value {
    json!({ "shape": shape })
}

/// A frame's samples as the array holds them.
enum Samples {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

impl Samples {
    /// `packed`'s samples, as [`FrameShape::pack`] packs them: 16-bit words little-endian.
    fn of(packed: &[u8], shape: FrameShape) -> Self {
        if shape.format.bytes_per_sample() == 1 {
            Self::U8(packed.to_vec())
        } else {
            let (words, _) = packed.as_chunks::<2>();
            Self::U16(words.iter().map(|w| u16::from_le_bytes(*w)).collect())
        }
    }

    /// Packed again.
    fn packed(self) -> Vec<u8> {
        match self {
            Self::U8(s) => s,
            Self::U16(s) => s.into_iter().flat_map(u16::to_le_bytes).collect(),
        }
    }

    /// Interleaved samples of `channels` channels made planes, one channel after another, or
    /// back with `planar` false (Tetera's).
    fn reordered(self, channels: usize, planar: bool) -> Self {
        fn go<T: Copy + Default>(s: Vec<T>, channels: usize, planar: bool) -> Vec<T> {
            let pixels = s.len() / channels;
            let mut out = vec![T::default(); s.len()];
            for p in 0..pixels {
                for c in 0..channels {
                    let (interleaved, plane) = (p * channels + c, c * pixels + p);
                    if planar {
                        out[plane] = s[interleaved];
                    } else {
                        out[interleaved] = s[plane];
                    }
                }
            }
            out
        }
        if channels == 1 {
            return self;
        }
        match self {
            Self::U8(s) => Self::U8(go(s, channels, planar)),
            Self::U16(s) => Self::U16(go(s, channels, planar)),
        }
    }
}

/// A dataset's image.
pub(crate) struct Image {
    store: Arc<FilesystemStore>,
    array: Array<FilesystemStore>,
    shape: FrameShape,
    folder: PathBuf,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("folder", &self.folder)
            .field("extent", &self.extent())
            .finish_non_exhaustive()
    }
}

impl Image {
    /// Makes the image of `spec`, of frames of `shape`, in `folder`: its group, and its array,
    /// as long as the frames planned, or the most its kind holds, if either is known.
    pub(crate) fn create(folder: &Path, spec: &DatasetSpec, shape: FrameShape) -> Result<Self> {
        let what = format!("making {}", folder.display());
        let store = Arc::new(FilesystemStore::new(folder).map_err(|e| zarr(e, &what))?);
        let mut attributes = Map::new();
        attributes.insert("ome".into(), ngff(spec));
        attributes.insert("tetera".into(), tetera(shape));
        let group = GroupBuilder::new()
            .attributes(attributes)
            .build(store.clone(), "/")
            .map_err(|e| zarr(e, &what))?;
        group.store_metadata().map_err(|e| zarr(e, &what))?;
        let extent = spec.planned.or(spec.kind.most_frames()).unwrap_or(0);
        let channels = shape.format.samples_per_pixel() as u64;
        let (height, width) = (u64::from(shape.height), u64::from(shape.width));
        let (data_type, fill): (_, FillValue) = if shape.format.bytes_per_sample() == 1 {
            (zarrs::array::data_type::uint8(), 0u8.into())
        } else {
            (zarrs::array::data_type::uint16(), 0u16.into())
        };
        let mut array_attributes = Map::new();
        array_attributes.insert("tetera".into(), tetera(shape));
        let array = ArrayBuilder::new(
            vec![extent, channels, height, width],
            vec![1, channels, height, width],
            data_type,
            fill,
        )
        .bytes_to_bytes_codecs(vec![Arc::new(ZstdCodec::new(ZSTD_LEVEL, false))])
        .dimension_names(Some(AXES))
        .attributes(array_attributes)
        .build(store.clone(), ARRAY)
        .map_err(|e| zarr(e, &what))?;
        let image = Self {
            store,
            array,
            shape,
            folder: folder.to_path_buf(),
        };
        image.store_metadata()?;
        Ok(image)
    }

    /// The image in `folder`, of frames of `shape`: refused if its array isn't of them.
    pub(crate) fn open(folder: &Path, shape: FrameShape) -> Result<Self> {
        let what = format!("opening {}", folder.display());
        let store = Arc::new(FilesystemStore::new(folder).map_err(|e| zarr(e, &what))?);
        let array = Array::open(store.clone(), ARRAY).map_err(|e| zarr(e, &what))?;
        let channels = shape.format.samples_per_pixel() as u64;
        let want = [channels, u64::from(shape.height), u64::from(shape.width)];
        let size = array.data_type().fixed_size();
        if array.shape().len() != 4
            || array.shape()[1..] != want
            || size != Some(shape.format.bytes_per_sample())
        {
            return Err(Error::internal(format!(
                "{what}: its array is {:?} of {:?}-byte samples, not of {} × {} {:?} frames",
                array.shape(),
                size,
                shape.width,
                shape.height,
                shape.format
            )));
        }
        Ok(Self {
            store,
            array,
            shape,
            folder: folder.to_path_buf(),
        })
    }

    /// How many frames long its array is, written or not.
    pub(crate) fn extent(&self) -> u64 {
        self.array.shape()[0]
    }

    /// Writes `packed`, frame `t`'s pixels, packed as [`FrameShape::pack`] packs them, and
    /// syncs it. The array grows to hold it, its length doubling.
    pub(crate) fn write(&mut self, t: u64, packed: &[u8]) -> Result<()> {
        if packed.len() != self.shape.bytes() {
            return Err(Error::internal(format!(
                "frame {t} of {} bytes, in an image of {}-byte frames",
                packed.len(),
                self.shape.bytes()
            )));
        }
        if t >= self.extent() {
            let longer = self.extent().saturating_mul(2).max(t + 1);
            self.resize(longer)?;
        }
        let channels = self.shape.format.samples_per_pixel();
        let samples = Samples::of(packed, self.shape).reordered(channels, true);
        // A frame all black is a frame too: it is kept, not left out as zarr leaves out a
        // chunk of the fill value alone.
        let options = CodecOptions::default().with_store_empty_chunks(true);
        let at = [t, 0, 0, 0];
        let stored = match samples {
            Samples::U8(s) => self.array.store_chunk_opt(&at, s, &options),
            Samples::U16(s) => self.array.store_chunk_opt(&at, s, &options),
        };
        stored.map_err(|e| zarr(e, format!("writing frame {t} to {}", self.folder.display())))
    }

    /// Frame `t`'s pixels, packed: `None` if it isn't there.
    pub(crate) fn read(&self, t: u64) -> Result<Option<Vec<u8>>> {
        if t >= self.extent() {
            return Ok(None);
        }
        let at = [t, 0, 0, 0];
        let what = || format!("reading frame {t} of {}", self.folder.display());
        let samples = if self.shape.format.bytes_per_sample() == 1 {
            let read = self.array.retrieve_chunk_if_exists::<Vec<u8>>(&at);
            read.map_err(|e| zarr(e, what()))?.map(Samples::U8)
        } else {
            let read = self.array.retrieve_chunk_if_exists::<Vec<u16>>(&at);
            read.map_err(|e| zarr(e, what()))?.map(Samples::U16)
        };
        let channels = self.shape.format.samples_per_pixel();
        Ok(samples.map(|s| s.reordered(channels, false).packed()))
    }

    /// Frame `t`'s chunk's file: `0\c\<t>\0\0\0`, by zarr v3's default chunk keys.
    pub(crate) fn chunk(&self, t: u64) -> PathBuf {
        self.store
            .key_to_fspath(&self.array.chunk_key(&[t, 0, 0, 0]))
    }

    /// The folder of the frames' chunks, `0\c`, holding a folder for each frame, named by
    /// its number.
    fn chunks(&self) -> PathBuf {
        self.folder.join("0").join("c")
    }

    /// Whether frame `t`'s chunk is there: its file, not empty. Its bytes aren't read.
    pub(crate) fn has(&self, t: u64) -> bool {
        t < self.extent() && std::fs::metadata(self.chunk(t)).is_ok_and(|m| m.len() > 0)
    }

    /// Takes frame `t`'s chunk away, if it is there: a frame written, then refused.
    pub(crate) fn unwrite(&self, t: u64) -> Result<()> {
        let at = [t, 0, 0, 0];
        let what = || format!("taking frame {t} from {}", self.folder.display());
        self.array.erase_chunk(&at).map_err(|e| zarr(e, what()))
    }

    /// Makes it hold `frames` frames: every chunk from frame `frames` on taken away, those
    /// past the array's end too, and the array cut to that length.
    pub(crate) fn settle(&mut self, frames: u64) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(self.chunks()) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let t = name.to_str().and_then(|n| n.parse::<u64>().ok());
                if t.is_some_and(|t| t >= frames) {
                    let path = entry.path();
                    std::fs::remove_dir_all(&path)
                        .map_err(|e| io(e, format!("removing {}", path.display())))?;
                }
            }
        }
        if self.extent() != frames {
            self.resize(frames)?;
        }
        Ok(())
    }

    /// Makes its array `frames` long, and replaces its metadata.
    fn resize(&mut self, frames: u64) -> Result<()> {
        let mut shape = self.array.shape().to_vec();
        shape[0] = frames;
        let what = || format!("making {} {frames} frames long", self.folder.display());
        self.array.set_shape(shape).map_err(|e| zarr(e, what()))?;
        self.store_metadata()
    }

    /// Replaces the array's metadata whole: zarrs would write it in place, where a reader
    /// meanwhile could read it part written.
    fn store_metadata(&self) -> Result<()> {
        let text = self.array.metadata().to_string_pretty();
        let array = self.folder.join("0");
        std::fs::create_dir_all(&array)
            .map_err(|e| io(e, format!("making {}", array.display())))?;
        replace(&array.join("zarr.json"), text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use tetera_core::PixelFormat;
    use tetera_core::frame::BayerPattern;
    use tetera_data_api::DatasetKind;

    fn packed(shape: FrameShape, seed: u8) -> Vec<u8> {
        (0..shape.bytes())
            .map(|i| (i as u8).wrapping_mul(7) ^ seed)
            .collect()
    }

    #[test]
    fn frames_of_each_format_read_back_as_written() {
        let formats = [
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Gbrg,
            },
            PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap(),
            PixelFormat::Mono8,
            PixelFormat::mono16(16).unwrap(),
            PixelFormat::Rgb8,
            PixelFormat::Rgb16,
        ];
        for format in formats {
            let scratch = Scratch::new();
            let shape = FrameShape::new(format, 6, 4).unwrap();
            let spec = DatasetSpec::new("x", DatasetKind::Burst).with_shape(shape);
            let mut image = Image::create(scratch.path(), &spec, shape).unwrap();
            assert_eq!(image.extent(), 0);
            let frames: Vec<_> = (0..3).map(|seed| packed(shape, seed)).collect();
            for (t, frame) in (0..).zip(&frames) {
                image.write(t, frame).unwrap();
            }
            assert_eq!(image.extent(), 4, "doubling: 1, 2, 4");
            let again = Image::open(scratch.path(), shape).unwrap();
            for (t, frame) in (0..).zip(&frames) {
                assert_eq!(again.read(t).unwrap().as_ref(), Some(frame), "{format:?}");
            }
            assert_eq!(again.read(3).unwrap(), None, "not written");
            assert_eq!(again.read(9).unwrap(), None, "past its end");
        }
    }

    #[test]
    fn rgb_is_kept_as_planes() {
        let scratch = Scratch::new();
        let shape = FrameShape::new(PixelFormat::Rgb8, 2, 1).unwrap();
        let spec = DatasetSpec::new("x", DatasetKind::Capture).with_shape(shape);
        let mut image = Image::create(scratch.path(), &spec, shape).unwrap();
        image.write(0, &[1, 2, 3, 4, 5, 6]).unwrap();
        let planes = image
            .array
            .retrieve_chunk::<Vec<u8>>(&[0, 0, 0, 0])
            .unwrap();
        assert_eq!(planes, [1, 4, 2, 5, 3, 6], "red, green, blue");
    }

    #[test]
    fn a_black_frame_is_kept() {
        let scratch = Scratch::new();
        let shape = FrameShape::new(PixelFormat::Mono8, 4, 4).unwrap();
        let spec = DatasetSpec::new("x", DatasetKind::Capture).with_shape(shape);
        let mut image = Image::create(scratch.path(), &spec, shape).unwrap();
        image.write(0, &[0; 16]).unwrap();
        assert!(image.has(0));
        assert_eq!(image.read(0).unwrap(), Some(vec![0; 16]));
    }

    #[test]
    fn its_chunks_are_where_zarr_puts_them() {
        let scratch = Scratch::new();
        let shape = FrameShape::new(PixelFormat::Mono8, 2, 2).unwrap();
        let spec = DatasetSpec::new("x", DatasetKind::Burst).with_shape(shape);
        let mut image = Image::create(scratch.path(), &spec, shape).unwrap();
        image.write(0, &[1; 4]).unwrap();
        image.write(1, &[2; 4]).unwrap();
        let want = scratch
            .path()
            .join("0")
            .join("c")
            .join("1")
            .join("0")
            .join("0")
            .join("0");
        assert_eq!(image.chunk(1), want, "compared by their parts");
        assert!(image.chunk(1).starts_with(image.chunks().join("1")));
        assert!(want.is_file(), "{}", want.display());
        assert!(image.has(1) && !image.has(2));
    }

    #[test]
    fn settling_cuts_it_to_the_frames_written() {
        let scratch = Scratch::new();
        let shape = FrameShape::new(PixelFormat::Mono8, 2, 2).unwrap();
        let mut spec = DatasetSpec::new("x", DatasetKind::Scan).with_shape(shape);
        spec.planned = Some(10);
        let mut image = Image::create(scratch.path(), &spec, shape).unwrap();
        assert_eq!(image.extent(), 10, "as long as planned");
        for t in 0..4 {
            image.write(t, &[t as u8 + 1; 4]).unwrap();
        }
        image.settle(2).unwrap();
        assert_eq!(image.extent(), 2);
        let again = Image::open(scratch.path(), shape).unwrap();
        assert_eq!(again.extent(), 2);
        assert_eq!(again.read(1).unwrap(), Some(vec![2; 4]));
        let c = scratch.path().join("0").join("c");
        let mut left: Vec<_> = std::fs::read_dir(c)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["0", "1"]);
    }

    #[test]
    fn an_image_of_other_frames_is_refused() {
        let scratch = Scratch::new();
        let shape = FrameShape::new(PixelFormat::Mono8, 2, 2).unwrap();
        let spec = DatasetSpec::new("x", DatasetKind::Burst).with_shape(shape);
        Image::create(scratch.path(), &spec, shape).unwrap();
        let wider = FrameShape::new(PixelFormat::Mono8, 3, 2).unwrap();
        assert!(Image::open(scratch.path(), wider).is_err());
        let deeper = FrameShape::new(PixelFormat::mono16(12).unwrap(), 2, 2).unwrap();
        assert!(Image::open(scratch.path(), deeper).is_err());
    }
}
