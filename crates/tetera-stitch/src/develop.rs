//! Developing a scan's tiles (ADR-0049, decisions 2 to 4): each frame through the calibration
//! set its scan names, in the ISP's order (ADR-0046, decision 15), to 8-bit sRGB, as the live
//! view shows it; with no set, as a capture's preview is (P1.24).
//!
//! | Frames | Through the set | Then shown |
//! |---|---|---|
//! | A Bayer mosaic | Its dark and its flat taken out, white-balanced on its sites, demosaiced by Malvar, He and Cutler's method, through its colour matrix | On sRGB's curve, black at 0 and white at its full scale |
//! | RGB | Its dark and its flat taken out, white-balanced, through its colour matrix | Bytes as they are, words on sRGB's curve to their full scale |
//! | Grey | Its dark and its flat taken out | The same, as RGB, each colour alike |
//!
//! **Each part is the ISP's pick** (ADR-0045, ADR-0046): the version's dark of the frame's own
//! exposure and gain, [`Version::dark_for`]; its flat less the flat's own dark, as gains; its
//! white balance; its colour matrix. A part the version hasn't, or whose master isn't of the
//! frame's size and kind, is left out and said once, as is a flat with no dark of its own.
//!
//! **Which version** ([`Development::of`]): the one the scan names; the set's current one, said,
//! if the sets no longer keep it; and as a capture's preview is, said, if they no longer keep
//! the set, or the scan names none.

use crate::scan::Named;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use tetera_ext_api::core::frame::PixelView;
use tetera_ext_api::core::{Error, FrameLayout, FrameMeta, PixelFormat, Result};
use tetera_ext_api::data::FrameShape;
use tetera_ext_api::node::{self, AnyImage, Channels, Raster, Sites, Value};
use tetera_imaging::colour::{self, Colours};
use tetera_imaging::correct;
use tetera_imaging::{
    Curve, Demosaic, DisplayTransform, Image, ImageMut, ImageRef, Integer, Levels, MosaicLayout,
    MosaicRef, demosaic, display,
};
use tetera_store::calibration::{Calibrations, Version};

/// How a scan's tiles are developed: through a version of a calibration set, or as a
/// capture's preview is. It says what it leaves out, each thing once ([`Development::said`]).
pub struct Development {
    through: Option<Through>,
    said: Mutex<Vec<String>>,
}

/// A version of a set, its parts prepared once.
struct Through {
    calibrations: Arc<Calibrations>,
    set: u32,
    version: Version,
    /// The flat's gains, and the raster a frame must be of for them: none where the version
    /// has no flat, its flat no dark, or its masters couldn't be read.
    flat: Option<(Raster, Value)>,
    /// The white balance's gains, in their fixed point.
    balance: Option<[u16; 3]>,
    /// The colour matrix, in its fixed point.
    matrix: Option<[i32; 9]>,
}

impl fmt::Debug for Development {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Development")
            .field("version", &self.version())
            .field("said", &self.said())
            .finish()
    }
}

impl Development {
    /// As a capture's preview is (P1.24): nothing taken out, nothing balanced.
    pub fn preview() -> Self {
        Self {
            through: None,
            said: Mutex::new(Vec::new()),
        }
    }

    /// Through the version of `calibrations` that `named` names, a scan's set: the set's
    /// current version, said, if the sets no longer keep that one; as a capture's preview is,
    /// said, if they no longer keep the set, or `named` is none.
    pub fn of(named: Option<Named>, calibrations: &Arc<Calibrations>) -> Self {
        let Some(named) = named else {
            let preview = Self::preview();
            preview.say(
                "The scan names no calibration set: its tiles are developed as a capture's \
                 preview is, with no dark, flat or colour taken out."
                    .to_owned(),
            );
            return preview;
        };
        let sets = calibrations.sets();
        let Some(set) = sets.sets.iter().find(|s| s.id == named.set) else {
            let preview = Self::preview();
            preview.say(format!(
                "The scan was taken under calibration set {}, which the sets no longer keep: its \
                 tiles are developed as a capture's preview is.",
                named.set
            ));
            return preview;
        };
        if let Some(version) = set.versions.iter().find(|v| v.version == named.version) {
            return Self::through(calibrations, set.id, version.clone());
        }
        let Some(current) = set.current() else {
            let preview = Self::preview();
            preview.say(format!(
                "Calibration set {} has no version: the scan's tiles are developed as a \
                 capture's preview is.",
                set.id
            ));
            return preview;
        };
        let development = Self::through(calibrations, set.id, current.clone());
        development.say(format!(
            "The scan was taken under calibration set {}'s version {}, which the set no longer \
             keeps: its tiles are developed through version {}, the set's current one.",
            set.id, named.version, current.version
        ));
        development
    }

    /// Through `version` of set `set`, of `calibrations`: its flat's gains, its white balance
    /// and its colour matrix prepared now. A part that can't be is left out, and said.
    pub fn through(calibrations: &Arc<Calibrations>, set: u32, version: Version) -> Self {
        let said = Mutex::new(Vec::new());
        let say = |what: String| {
            said.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(what)
        };
        let name = format!("Set {set}'s version {}", version.version);
        let flat = match &version.flat {
            None => None,
            Some(flat) => match flat.dark {
                None => {
                    say(format!(
                        "{name} has a flat with no dark of its own yet: the tiles are developed \
                         without the flat, as the ISP leaves it out."
                    ));
                    None
                }
                Some(dark) => {
                    let gains = calibrations.master(set, &flat.master).and_then(|f| {
                        let d = calibrations.master(set, &dark)?;
                        gains(&subtracted(&f, &d)?)
                    });
                    match gains {
                        Ok(gains) => Some((flat.master.raster, gains)),
                        Err(e) => {
                            say(format!(
                                "{name}'s flat couldn't be read, so the tiles are developed \
                                 without it: {e}"
                            ));
                            None
                        }
                    }
                }
            },
        };
        let balance = (version.white_balance.as_ref()).and_then(|part| {
            colour::fixed_gains(part.gains)
                .map_err(|e| say(format!("{name}'s white balance is left out: {e}")))
                .ok()
        });
        let matrix = (version.colour_matrix.as_ref()).and_then(|part| {
            colour::fixed_matrix(&part.matrix)
                .map_err(|e| say(format!("{name}'s colour matrix is left out: {e}")))
                .ok()
        });
        Self {
            through: Some(Through {
                calibrations: calibrations.clone(),
                set,
                version,
                flat,
                balance,
                matrix,
            }),
            said,
        }
    }

    /// The set and the version it develops through: none if as a capture's preview is.
    pub fn version(&self) -> Option<(u32, u32)> {
        (self.through.as_ref()).map(|t| (t.set, t.version.version))
    }

    /// What it has said, in the order it first said each.
    pub fn said(&self) -> Vec<String> {
        self.said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Says `what`, unless it has.
    fn say(&self, what: String) {
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        if !said.contains(&what) {
            said.push(what);
        }
    }

    /// `frame`, taken as `meta` says, developed: 8-bit RGB, at its full size. A Bayer mosaic,
    /// grey or RGB; any other format is refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind).
    pub fn develop(&self, frame: &impl PixelView, meta: &FrameMeta) -> Result<Image<u8>> {
        let format = frame.layout().format;
        let bits = shown_bits(format)?;
        let mut value = Value::from_frame(frame)?;
        let mut matrix = None;
        if let Some(through) = &self.through {
            let exposure_ms = meta.exposure.as_secs_f64() * 1_000.0;
            value = through.corrected(value, exposure_ms, meta.gain, bits, &|s| self.say(s))?;
            matrix = through.matrix;
        }
        shown(&value, bits, matrix.as_ref())
    }
}

impl Through {
    /// `value`, a frame of `bits` exposed for `exposure_ms` at `gain`, less its dark, its flat
    /// divided out and white-balanced, as the version has each for it.
    fn corrected(
        &self,
        mut value: Value,
        exposure_ms: f64,
        gain: f64,
        bits: u8,
        say: &dyn Fn(String),
    ) -> Result<Value> {
        let raster = value
            .raster()
            .ok_or_else(|| Error::internal("a frame's value has no raster"))?;
        let name = format!("Set {}'s version {}", self.set, self.version.version);
        match self.version.dark_for(exposure_ms, gain) {
            None => say(format!(
                "{name} has no dark for frames of {exposure_ms} ms at a gain of {gain}: they are \
                 developed with their dark left in."
            )),
            Some(dark) if dark.master.raster != raster => say(format!(
                "{name}'s dark for {exposure_ms} ms at a gain of {gain} is of {}, the frames \
                 of {}: it is left out.",
                described(&dark.master.raster),
                described(&raster)
            )),
            Some(dark) => match self.calibrations.master(self.set, &dark.master) {
                Ok(master) => value = subtracted(&value, &master)?,
                Err(e) => say(format!(
                    "{name}'s dark for {exposure_ms} ms at a gain of {gain} couldn't be read, \
                     so it is left out: {e}"
                )),
            },
        }
        match &self.flat {
            Some((of, _)) if *of != raster => say(format!(
                "{name}'s flat is of {}, the frames of {}: it is left out.",
                described(of),
                described(&raster)
            )),
            Some((_, gains)) => value = flattened(&value, gains, bits)?,
            None => {}
        }
        if let Some(gains) = self.balance {
            value = balanced(&value, gains, bits)?;
        }
        Ok(value)
    }
}

/// The bits a frame of `format` carries in each sample, as its preview shows it: refused for
/// a format a preview doesn't show.
fn shown_bits(format: PixelFormat) -> Result<u8> {
    match format {
        PixelFormat::Bayer8 { .. } | PixelFormat::Mono8 | PixelFormat::Rgb8 => Ok(8),
        PixelFormat::Bayer16 {
            significant_bits, ..
        }
        | PixelFormat::Mono16 { significant_bits } => Ok(significant_bits.clamp(1, 16)),
        PixelFormat::Rgb16 => Ok(16),
        other => Err(Error::invalid_argument(format!(
            "a scan's tiles are developed from Bayer mosaics, grey and RGB, not {other:?}"
        ))),
    }
}

/// The largest value `bits` bits hold.
fn full(bits: u8) -> u32 {
    (1u32 << bits.clamp(1, 16)) - 1
}

/// What a raster is, to say: its size and its kind.
fn described(raster: &Raster) -> String {
    let kind = match raster.kind {
        node::RasterKind::Raw { .. } => "raw mosaics",
        node::RasterKind::Image { channels, .. } => match channels {
            Channels::One => "grey images",
            Channels::Three => "RGB images",
            Channels::Four => "RGBA images",
        },
        node::RasterKind::Mask => "masks",
    };
    format!("{} × {} {kind}", raster.width, raster.height)
}

// The ISP's corrections on the host, as `tetera-nodes-isp`'s steps make them (P3.06, P3.07).

/// `image`, as `tetera-imaging` reads it.
fn view<T: node::Sample + Integer>(image: &node::Image<T>) -> Result<ImageRef<'_, T>> {
    let channels = image.channels().count() as u8;
    ImageRef::new(
        image.width(),
        image.height(),
        channels,
        image.stride(),
        image.samples(),
    )
}

/// An image of `width × height` pixels of `channels`, its rows packed, as `fill` writes it.
fn written<T: node::Sample + Integer>(
    width: u32,
    height: u32,
    channels: Channels,
    fill: impl FnOnce(ImageMut<'_, T>) -> Result<()>,
) -> Result<node::Image<T>> {
    let n = width as usize * height as usize * channels.count();
    let mut samples = vec![T::default(); n];
    let count = channels.count() as u8;
    fill(ImageMut::packed(width, height, count, &mut samples)?)?;
    node::Image::new(width, height, channels, samples)
}

/// The sites `sites` of `mosaic`, as `tetera-imaging` reads them.
fn mosaic_view<'a, S: node::Sample + Integer>(
    mosaic: &node::Mosaic,
    sites: &'a node::Image<S>,
) -> Result<MosaicRef<'a, S>> {
    let layout = MosaicLayout {
        width: sites.width(),
        height: sites.height(),
        pattern: mosaic.pattern(),
        significant_bits: mosaic.significant_bits(),
    };
    MosaicRef::new(layout, sites.stride(), sites.samples())
}

/// `frame` less `dark`, sample by sample, clamped at zero: a raw mosaic, or an image of bytes
/// or words, the two of one raster.
fn subtracted(frame: &Value, dark: &Value) -> Result<Value> {
    let unlike = || {
        Error::invalid_argument(format!(
            "a dark of {} for a frame of {}",
            dark.port_type(),
            frame.port_type()
        ))
    };
    fn less<T: node::Sample + Integer>(
        frame: &node::Image<T>,
        dark: &node::Image<T>,
    ) -> Result<node::Image<T>> {
        let (f, d) = (view(frame)?, view(dark)?);
        written(frame.width(), frame.height(), frame.channels(), |out| {
            correct::subtract_into(f, d, out)
        })
    }
    match (frame, dark) {
        (Value::Raw(f), Value::Raw(d)) => {
            let sites = match (f.sites(), d.sites()) {
                (Sites::U8(a), Sites::U8(b)) => Sites::from(less(a, b)?),
                (Sites::U16(a), Sites::U16(b)) => Sites::from(less(a, b)?),
                _ => return Err(unlike()),
            };
            node::Mosaic::new(f.pattern(), f.significant_bits(), sites).map(Value::Raw)
        }
        (Value::Image(AnyImage::U8(a)), Value::Image(AnyImage::U8(b))) => Ok(less(a, b)?.into()),
        (Value::Image(AnyImage::U16(a)), Value::Image(AnyImage::U16(b))) => Ok(less(a, b)?.into()),
        _ => Err(unlike()),
    }
}

/// A flat less its dark, as gains: four classes of a mosaic's sites, or each channel of an
/// image, each to its own mean.
fn gains(less: &Value) -> Result<Value> {
    let made = match less {
        Value::Raw(mosaic) => match mosaic.sites() {
            Sites::U8(sites) => correct::mosaic_gains(mosaic_view(mosaic, sites)?)?,
            Sites::U16(sites) => correct::mosaic_gains(mosaic_view(mosaic, sites)?)?,
        },
        Value::Image(AnyImage::U8(image)) => correct::image_gains(view(image)?)?,
        Value::Image(AnyImage::U16(image)) => correct::image_gains(view(image)?)?,
        other => {
            return Err(Error::invalid_argument(format!(
                "a flat field is made of a mosaic or an image of bytes or words, not {}",
                other.port_type()
            )));
        }
    };
    let channels = Channels::try_from(made.channels()).map_err(Error::internal)?;
    let (w, h) = (made.width(), made.height());
    Ok(node::Image::new(w, h, channels, made.into_samples())?.into())
}

/// `frame`, of `bits`, its flat divided out by `gains`, rounded and clamped to its full scale.
fn flattened(frame: &Value, gains: &Value, bits: u8) -> Result<Value> {
    let Value::Image(AnyImage::U16(gains)) = gains else {
        return Err(Error::internal("a flat's gains are words"));
    };
    fn times<T: node::Sample + Integer>(
        frame: &node::Image<T>,
        gains: &node::Image<u16>,
        max: u32,
    ) -> Result<node::Image<T>> {
        let (f, g) = (view(frame)?, view(gains)?);
        written(frame.width(), frame.height(), frame.channels(), |out| {
            correct::flatten_into(f, g, max, out)
        })
    }
    let max = full(bits);
    match frame {
        Value::Raw(mosaic) => {
            let sites = match mosaic.sites() {
                Sites::U8(sites) => Sites::from(times(sites, gains, max)?),
                Sites::U16(sites) => Sites::from(times(sites, gains, max)?),
            };
            node::Mosaic::new(mosaic.pattern(), mosaic.significant_bits(), sites).map(Value::Raw)
        }
        Value::Image(AnyImage::U8(image)) => Ok(times(image, gains, max)?.into()),
        Value::Image(AnyImage::U16(image)) => Ok(times(image, gains, max)?.into()),
        other => Err(Error::invalid_argument(format!(
            "a flat field divides out of mosaics and images of bytes or words, not {}",
            other.port_type()
        ))),
    }
}

/// `frame`, of `bits`, white-balanced by `gains`: a mosaic's sites by their colour, an RGB
/// image's samples by their channel. Grey as it is.
fn balanced(frame: &Value, gains: [u16; 3], bits: u8) -> Result<Value> {
    fn by<T: node::Sample + Integer>(
        frame: &node::Image<T>,
        colours: Colours,
        gains: [u16; 3],
        max: u32,
    ) -> Result<node::Image<T>> {
        let f = view(frame)?;
        written(frame.width(), frame.height(), frame.channels(), |out| {
            colour::balance_into(f, colours, gains, max, out)
        })
    }
    let max = full(bits);
    match frame {
        Value::Raw(mosaic) => {
            let colours = Colours::Mosaic(mosaic.pattern());
            let sites = match mosaic.sites() {
                Sites::U8(sites) => Sites::from(by(sites, colours, gains, max)?),
                Sites::U16(sites) => Sites::from(by(sites, colours, gains, max)?),
            };
            node::Mosaic::new(mosaic.pattern(), mosaic.significant_bits(), sites).map(Value::Raw)
        }
        Value::Image(AnyImage::U8(image)) if image.channels() == Channels::Three => {
            Ok(by(image, Colours::Rgb, gains, max)?.into())
        }
        Value::Image(AnyImage::U16(image)) if image.channels() == Channels::Three => {
            Ok(by(image, Colours::Rgb, gains, max)?.into())
        }
        _ => Ok(frame.clone()),
    }
}

// Shown as a capture's preview shows a frame (P1.24), the colour matrix after demosaicing.

/// `value`, a frame of `bits`, as the live view shows it: 8-bit RGB, through `matrix` where it
/// is in colour.
fn shown(value: &Value, bits: u8, matrix: Option<&[i32; 9]>) -> Result<Image<u8>> {
    let curve = |image: Image<u16>, white: u32| {
        let transform = DisplayTransform::uniform(
            image.channels(),
            Levels::full(white.min(u32::from(u16::MAX)) as u16),
            Curve::Srgb,
        )?;
        display(image.view(), &transform)
    };
    let through = |image: Image<u16>, white: u32| match (matrix, image.channels()) {
        (Some(m), 3) => colour::colour_matrix(image.view(), m, white),
        _ => Ok(image),
    };
    let shown = match value {
        Value::Raw(mosaic) => {
            let rgb: Image<u16> = match mosaic.sites() {
                Sites::U8(s) => demosaic(mosaic_view(mosaic, s)?, Demosaic::MalvarHeCutler)?,
                Sites::U16(s) => demosaic(mosaic_view(mosaic, s)?, Demosaic::MalvarHeCutler)?,
            };
            let white = full(mosaic.significant_bits());
            curve(through(rgb, white)?, white)?
        }
        Value::Image(AnyImage::U16(image)) => {
            let white = full(bits);
            curve(through(packed(image)?, white)?, white)?
        }
        Value::Image(AnyImage::U8(image)) => {
            let image = packed(image)?;
            match (matrix, image.channels()) {
                (Some(m), 3) => colour::colour_matrix(image.view(), m, 255)?,
                _ => image,
            }
        }
        other => {
            return Err(Error::internal(format!(
                "a frame came as {}, not a mosaic or an image",
                other.port_type()
            )));
        }
    };
    in_colour(shown)
}

/// `image`'s samples, its rows packed, as `tetera-imaging` holds them.
fn packed<T: node::Sample + Integer>(image: &node::Image<T>) -> Result<Image<T>> {
    Ok(view(image)?.to_image())
}

/// `image` in RGB: grey with each colour alike, RGB as it is.
fn in_colour(image: Image<u8>) -> Result<Image<u8>> {
    match image.channels() {
        3 => Ok(image),
        1 => {
            let (w, h) = (image.width(), image.height());
            let samples = (image.rows())
                .flat_map(|row| row.iter().flat_map(|&v| [v, v, v]))
                .collect();
            Image::new(w, h, 3, samples)
        }
        n => Err(Error::internal(format!(
            "a developed tile of {n} channels, not 1 or 3"
        ))),
    }
}

/// A frame's pixels as the store gives them back, packed row after row
/// ([`FrameShape::pack`]): a view of them, to develop. P1.24's, in `tetera-wf-capture`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    layout: FrameLayout,
    data: Vec<u8>,
}

impl Packed {
    /// `data`, packed pixels of a frame of `shape`: refused, as
    /// [`ErrorKind::Internal`](tetera_ext_api::core::ErrorKind), if there are too few of them.
    pub fn new(shape: &FrameShape, data: Vec<u8>) -> Result<Self> {
        let layout =
            FrameLayout::with_stride(shape.format, shape.width, shape.height, shape.row_bytes())?;
        if data.len() < layout.bytes() {
            return Err(Error::internal(format!(
                "a {} × {} frame's packed pixels are {} bytes, not {}",
                shape.width,
                shape.height,
                data.len(),
                layout.bytes()
            )));
        }
        Ok(Self { layout, data })
    }
}

impl PixelView for Packed {
    fn layout(&self) -> &FrameLayout {
        &self.layout
    }

    fn data(&self) -> &[u8] {
        &self.data
    }
}
