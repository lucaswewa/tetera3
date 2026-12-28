//! The masters' files: each written whole and flushed to the disk before the index names
//! it, read back as a node's value, and checked against the index as the sets open.

use super::index::Master;
use std::io::Write;
use std::path::Path;
use tetera_core::{Error, Result};
use tetera_node_api::{
    AnyImage, Channels, Image, Mosaic, Raster, RasterKind, SampleType, Sites, Value,
};

/// What a failure of the file `path` says.
pub(crate) fn io(path: &Path, e: std::io::Error) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

/// The raster of `pixels`, if they are what a master holds: a raw mosaic, or an image of
/// bytes or words, on the host.
pub(crate) fn raster_of(pixels: &Value) -> Result<Raster> {
    match pixels {
        Value::Raw(mosaic) => Ok(mosaic.raster()),
        Value::Image(image @ (AnyImage::U8(_) | AnyImage::U16(_))) => Ok(image.raster()),
        other => Err(not_a_master(other)),
    }
}

/// What `value`, which no master holds, says.
fn not_a_master(value: &Value) -> Error {
    Error::invalid_argument(format!(
        "a master is a raw mosaic, or an image of u8 or u16, on the host: not {}{}",
        value.port_type(),
        if value.on_gpu() { ", on a GPU" } else { "" }
    ))
}

/// `pixels`' samples, little-endian, row by row without the rows' padding.
fn bytes_of(pixels: &Value) -> Result<Vec<u8>> {
    fn of_bytes(image: &Image<u8>) -> Vec<u8> {
        image.rows().flatten().copied().collect()
    }
    fn of_words(image: &Image<u16>) -> Vec<u8> {
        image
            .rows()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }
    Ok(match pixels {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => of_bytes(sites),
            Sites::U16(sites) => of_words(sites),
        },
        Value::Image(AnyImage::U8(image)) => of_bytes(image),
        Value::Image(AnyImage::U16(image)) => of_words(image),
        other => return Err(not_a_master(other)),
    })
}

/// Writes `pixels` to `path`, whole, and flushes it to the disk.
pub(crate) fn write(path: &Path, pixels: &Value) -> Result<()> {
    let bytes = bytes_of(pixels)?;
    let mut file = std::fs::File::create(path).map_err(|e| io(path, e))?;
    file.write_all(&bytes).map_err(|e| io(path, e))?;
    file.sync_all().map_err(|e| io(path, e))
}

/// A folder for a version's files at `path`, empty: what a stop between a version's files
/// and the index left there removed first. No version the index names is ever there, as a
/// version's folder is the one after its set's newest.
pub(crate) fn fresh(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(path, e)),
    }
    std::fs::create_dir_all(path).map_err(|e| io(path, e))
}

/// Why the file `path` can't be `master`'s, if it can't: it is missing, unreadable, or of
/// another size than its raster's.
pub(crate) fn check(path: &Path, master: &Master) -> std::result::Result<(), String> {
    let len = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta.len(),
        Ok(_) => return Err(format!("{} isn't a file", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("its file {} is missing", path.display()));
        }
        Err(e) => return Err(format!("its file {} can't be read: {e}", path.display())),
    };
    match len == master.bytes() {
        true => Ok(()),
        false => Err(format!(
            "its file {} is {len} bytes, not the {} its pixels take",
            path.display(),
            master.bytes()
        )),
    }
}

/// `master`'s pixels, read from `path`.
pub(crate) fn read(path: &Path, master: &Master) -> Result<Value> {
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    if bytes.len() as u64 != master.bytes() {
        return Err(Error::internal(format!(
            "{} is {} bytes, not the {} its pixels take",
            path.display(),
            bytes.len(),
            master.bytes()
        )));
    }
    let context = |e: Error| e.context(path.display().to_string());
    let Raster {
        kind,
        width,
        height,
    } = master.raster;
    let value = match kind {
        RasterKind::Raw {
            pattern,
            significant_bits,
            sample,
        } => {
            let sites: Sites = match sample {
                SampleType::U8 => Image::new(width, height, Channels::One, bytes)
                    .map_err(context)?
                    .into(),
                SampleType::U16 => Image::new(width, height, Channels::One, words(&bytes))
                    .map_err(context)?
                    .into(),
                SampleType::F32 => return Err(unread(path, &master.raster)),
            };
            Value::Raw(Mosaic::new(pattern, significant_bits, sites).map_err(context)?)
        }
        RasterKind::Image { channels, sample } => match sample {
            SampleType::U8 => Image::new(width, height, channels, bytes)
                .map_err(context)?
                .into(),
            SampleType::U16 => Image::new(width, height, channels, words(&bytes))
                .map_err(context)?
                .into(),
            SampleType::F32 => return Err(unread(path, &master.raster)),
        },
        RasterKind::Mask => return Err(unread(path, &master.raster)),
    };
    Ok(value)
}

/// `bytes` as little-endian words.
fn words(bytes: &[u8]) -> Vec<u16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|b| u16::from_le_bytes(*b)).collect()
}

/// What a master's file of a raster no master holds says.
fn unread(path: &Path, raster: &Raster) -> Error {
    Error::internal(format!(
        "{}: no master holds {}",
        path.display(),
        raster.port_type()
    ))
}
