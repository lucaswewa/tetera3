//! The slide under the simulated camera: which specimen lies on it, how each kind is set,
//! and whether it is on the stage at all (microscope's simulated camera's samples).
//!
//! - **Each kind keeps its own settings,** so choosing blobs again after tissue brings the
//!   blobs back as they were, as microscope's settings did. Only the kind on the slide is
//!   built; changing another kind's settings checks them, and keeps them for when it is
//!   chosen.
//! - **A specimen is built as the camera builds its own,** with [`SpecimenConfig::build`]
//!   or [`SlideImage::new`] and [`Options::new`], so that it takes the GPU's renderer when
//!   one is installed, and draws the same on either.
//! - **A picture is uploaded** ([`Slide::upload`]): one the camera started with, from a
//!   file its settings named, is shown as it was laid, and can't be laid again here.
//! - **The calibration targets** (P3.08), a stage micrometer and a colour chart, lie on it
//!   as the camera's settings placed them, or centred on the origin.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_sim_sample::blobs::MOST_COLOURS;
use tetera_sim_sample::slide::MOST_PICTURE_PIXEL;
use tetera_sim_sample::{
    BlobConfig, Blobs, Glass, GlassConfig, Kind, LEAST_PIXEL, Layout, Options, Picture, SlideImage,
    Specimen, SpecimenConfig, Surface, Target, TargetConfig, TargetKind, Tissue, TissueConfig,
};

/// How far apart repeating blobs repeat, µm, in x and in y: every 2 mm, as microscope's
/// repeating sample did.
pub const REPEAT_PERIOD_UM: f64 = 2_000.0;

/// The side of an uploaded picture's pixels on the slide until another is set, µm:
/// microscope's.
pub const DEFAULT_PICTURE_PIXEL_UM: f64 = 0.25;

/// What a list of colours looks like: HTML hex colours, separated by semicolons, as
/// microscope's `colour` setting took them.
pub const COLOURS_PATTERN: &str = r"^\s*#[0-9a-fA-F]{6}(\s*;\s*#[0-9a-fA-F]{6})*\s*;?\s*$";

/// What lies on the slide: microscope's `sample_type`, with clear glass besides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleType {
    /// Sparse coloured blobs on clear glass.
    #[default]
    Blobs,
    /// A section of tissue, stained with haematoxylin and eosin.
    Tissue,
    /// A picture, uploaded, laid on the slide.
    Image,
    /// Clear glass, with nothing on it.
    Glass,
    /// A stage micrometer: lines 10 µm apart, across and down (P3.08).
    Micrometer,
    /// A colour chart: 24 patches, 6 across and 4 down (P3.08).
    ColourChart,
}

impl SampleType {
    /// Its name, as it serialises.
    pub fn name(self) -> &'static str {
        match self {
            SampleType::Blobs => "blobs",
            SampleType::Tissue => "tissue",
            SampleType::Image => "image",
            SampleType::Glass => "glass",
            SampleType::Micrometer => "micrometer",
            SampleType::ColourChart => "colour_chart",
        }
    }

    /// The calibration target it is, if it is one.
    pub fn target(self) -> Option<TargetKind> {
        match self {
            SampleType::Micrometer => Some(TargetKind::Micrometer),
            SampleType::ColourChart => Some(TargetKind::ColourChart),
            _ => None,
        }
    }

    /// The sample type of a specimen of `kind`, if it is one of these.
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::Blobs => Some(SampleType::Blobs),
            Kind::Tissue => Some(SampleType::Tissue),
            Kind::Image => Some(SampleType::Image),
            Kind::Glass => Some(SampleType::Glass),
            Kind::Micrometer => Some(SampleType::Micrometer),
            Kind::ColourChart => Some(SampleType::ColourChart),
            _ => None,
        }
    }
}

/// The picture on the slide, as the `sample_image` property shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PictureInfo {
    /// The name it was uploaded with, if it was given one: none for the picture the camera
    /// started with.
    pub name: Option<String>,
    /// Its width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// Whether it was uploaded here, so that it can be laid again with another pixel or
    /// layout: not the picture the camera started with.
    pub uploaded: bool,
}

/// The picture an image's specimen is laid from.
#[derive(Debug, Clone)]
enum Source {
    /// Uploaded here, with its name if it was given one: laid again as asked.
    Uploaded {
        picture: Arc<Picture>,
        name: Option<String>,
    },
    /// The camera's own, as it started, from a file its settings named: laid as it was.
    Started(Arc<dyn Specimen>),
}

/// The slide: each kind's settings, the kind on it, the specimen they build, and whether it
/// is on the stage.
pub(crate) struct Slide {
    kind: SampleType,
    loaded: bool,
    blobs: BlobConfig,
    tissue: TissueConfig,
    glass: GlassConfig,
    micrometer: TargetConfig,
    colour_chart: TargetConfig,
    /// The picture, once one is uploaded, or the one the camera started with.
    picture: Option<Source>,
    /// The side of the picture's pixels on the slide, µm.
    pixel: f64,
    layout: Layout,
    /// The surface the picture lies on.
    surface: Surface,
    /// The specimen of `kind`, as it is set: on the stage while `loaded`.
    specimen: Arc<dyn Specimen>,
}

impl Slide {
    /// The slide as the camera holds it: `specimen` on the stage, or none if the slide is off
    /// it. Each kind the camera doesn't hold takes its defaults; a slide off the stage, or
    /// a specimen of a kind not known here, is taken to be blobs, built anew.
    pub(crate) fn found(specimen: Option<Arc<dyn Specimen>>) -> Result<Self> {
        let mut slide = Slide {
            kind: SampleType::Blobs,
            loaded: specimen.is_some(),
            blobs: BlobConfig::default(),
            tissue: TissueConfig::default(),
            glass: GlassConfig::default(),
            micrometer: TargetConfig::default(),
            colour_chart: TargetConfig::default(),
            picture: None,
            pixel: DEFAULT_PICTURE_PIXEL_UM,
            layout: Layout::default(),
            surface: Surface::FLAT,
            specimen: Arc::new(Glass::default()),
        };
        let held = specimen.and_then(|s| SampleType::of(s.kind()).map(|kind| (kind, s)));
        let Some((kind, specimen)) = held else {
            slide.specimen = slide.build(SampleType::Blobs)?;
            return Ok(slide);
        };
        let any = specimen.as_any();
        if let Some(blobs) = any.downcast_ref::<Blobs>() {
            slide.blobs = blobs.config().clone();
        } else if let Some(tissue) = any.downcast_ref::<Tissue>() {
            slide.tissue = tissue.config().clone();
        } else if let Some(target) = any.downcast_ref::<Target>() {
            match target.target() {
                TargetKind::Micrometer => slide.micrometer = *target.config(),
                TargetKind::ColourChart => slide.colour_chart = *target.config(),
            }
        } else if let Some(image) = any.downcast_ref::<SlideImage>() {
            slide.pixel = image.pixel();
            slide.layout = image.layout();
            slide.surface = specimen.surface();
            slide.picture = Some(Source::Started(specimen.clone()));
        } else if kind == SampleType::Glass {
            slide.glass = GlassConfig {
                surface: specimen.surface(),
            };
        }
        slide.kind = kind;
        slide.specimen = specimen;
        Ok(slide)
    }

    /// The kind on the slide.
    pub(crate) fn kind(&self) -> SampleType {
        self.kind
    }

    /// Whether the slide is on the stage.
    pub(crate) fn loaded(&self) -> bool {
        self.loaded
    }

    /// What the camera is to see: the specimen, while the slide is on the stage.
    pub(crate) fn on_stage(&self) -> Option<Arc<dyn Specimen>> {
        self.loaded.then(|| self.specimen.clone())
    }

    /// Puts the slide on the stage, or takes it off.
    pub(crate) fn set_loaded(&mut self, loaded: bool) -> Result<()> {
        self.loaded = loaded;
        Ok(())
    }

    /// Lays a specimen of `kind` on the slide, as its settings are.
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) for a picture before one is
    /// uploaded.
    pub(crate) fn set_kind(&mut self, kind: SampleType) -> Result<()> {
        self.specimen = self.build(kind)?;
        self.kind = kind;
        Ok(())
    }

    /// The calibration target on the slide, as it lies, if one does: off the stage or not.
    pub(crate) fn target(&self) -> Option<(TargetKind, TargetConfig)> {
        let kind = self.kind.target()?;
        let config = match kind {
            TargetKind::Micrometer => self.micrometer,
            TargetKind::ColourChart => self.colour_chart,
        };
        Some((kind, config))
    }

    /// The surface of the slide the specimen on it lies on.
    pub(crate) fn surface(&self) -> Surface {
        self.specimen.surface()
    }

    /// The blobs' settings.
    pub(crate) fn blobs(&self) -> &BlobConfig {
        &self.blobs
    }

    /// Changes the blobs' settings as `change` does: built anew, if blobs lie on the slide.
    pub(crate) fn set_blobs(&mut self, change: impl FnOnce(&mut BlobConfig)) -> Result<()> {
        let mut blobs = self.blobs.clone();
        change(&mut blobs);
        blobs.check()?;
        let old = std::mem::replace(&mut self.blobs, blobs);
        self.rebuilt(SampleType::Blobs)
            .inspect_err(|_| self.blobs = old)
    }

    /// The tissue's settings.
    pub(crate) fn tissue(&self) -> &TissueConfig {
        &self.tissue
    }

    /// Changes the tissue's settings as `change` does: built anew, if tissue lies on the
    /// slide.
    pub(crate) fn set_tissue(&mut self, change: impl FnOnce(&mut TissueConfig)) -> Result<()> {
        let mut tissue = self.tissue.clone();
        change(&mut tissue);
        tissue.stain.check()?;
        let old = std::mem::replace(&mut self.tissue, tissue);
        self.rebuilt(SampleType::Tissue)
            .inspect_err(|_| self.tissue = old)
    }

    /// The picture on the slide, if there is one.
    pub(crate) fn picture(&self) -> Option<PictureInfo> {
        match self.picture.as_ref()? {
            Source::Uploaded { picture, name } => Some(PictureInfo {
                name: name.clone(),
                width: picture.width(),
                height: picture.height(),
                uploaded: true,
            }),
            Source::Started(specimen) => {
                let image = specimen.as_any().downcast_ref::<SlideImage>()?;
                let (width, height) = image.size();
                Some(PictureInfo {
                    name: None,
                    width,
                    height,
                    uploaded: false,
                })
            }
        }
    }

    /// The side of the picture's pixels on the slide, µm.
    pub(crate) fn pixel(&self) -> f64 {
        self.pixel
    }

    /// How the picture lies on the slide.
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    /// Lays the picture with pixels `pixel` µm across, as `layout` says: laid anew, if it
    /// lies on the slide. [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) if it is the
    /// picture the camera started with, which isn't held here to lay again.
    pub(crate) fn set_picture_lay(&mut self, pixel: f64, layout: Layout) -> Result<()> {
        if (pixel, layout) == (self.pixel, self.layout) {
            return Ok(());
        }
        if !(pixel.is_finite() && (LEAST_PIXEL..=MOST_PICTURE_PIXEL).contains(&pixel)) {
            return Err(Error::invalid_argument(format!(
                "a picture's pixel of {pixel} µm: from {LEAST_PIXEL} to {MOST_PICTURE_PIXEL} µm"
            )));
        }
        let picture = match &self.picture {
            Some(Source::Started(_)) => {
                return Err(Error::invalid_argument(
                    "the picture the camera started with is laid as its settings say: upload \
                     it to lay it otherwise",
                ));
            }
            Some(Source::Uploaded { picture, .. }) => Some(picture.clone()),
            None => None,
        };
        let old = (self.pixel, self.layout);
        (self.pixel, self.layout) = (pixel, layout);
        // Laid as it would be, even while another kind lies on the slide, so that what can't
        // be laid is refused now.
        if let Some(picture) = picture {
            match self.lay(&picture) {
                Ok(laid) if self.kind == SampleType::Image => self.specimen = laid,
                Ok(_) => {}
                Err(e) => {
                    (self.pixel, self.layout) = old;
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Lays `picture`, uploaded with `name`, on the slide, and puts the slide on the stage:
    /// laid as the pixel and layout are set.
    pub(crate) fn upload(&mut self, picture: Picture, name: Option<String>) -> Result<()> {
        let picture = Arc::new(picture);
        let specimen = self.lay(&picture)?;
        self.picture = Some(Source::Uploaded { picture, name });
        self.specimen = specimen;
        self.kind = SampleType::Image;
        self.loaded = true;
        Ok(())
    }

    /// Builds the specimen of `kind` again, if it lies on the slide, as its settings are now.
    fn rebuilt(&mut self, kind: SampleType) -> Result<()> {
        if self.kind == kind {
            self.specimen = self.build(kind)?;
        }
        Ok(())
    }

    /// A specimen of `kind`, as its settings are.
    fn build(&self, kind: SampleType) -> Result<Arc<dyn Specimen>> {
        let config = match kind {
            SampleType::Blobs => SpecimenConfig::Blobs(self.blobs.clone()),
            SampleType::Tissue => SpecimenConfig::Tissue(self.tissue.clone()),
            SampleType::Glass => SpecimenConfig::Glass(self.glass),
            SampleType::Micrometer => SpecimenConfig::Micrometer(self.micrometer),
            SampleType::ColourChart => SpecimenConfig::ColourChart(self.colour_chart),
            SampleType::Image => {
                return match &self.picture {
                    Some(Source::Uploaded { picture, .. }) => self.lay(picture),
                    Some(Source::Started(specimen)) => Ok(specimen.clone()),
                    None => Err(Error::invalid_argument(
                        "no picture has been uploaded: upload one to `sample_image` first",
                    )),
                };
            }
        };
        config.build()
    }

    /// `picture`, laid on the slide as the pixel and layout are set, as the camera builds a
    /// specimen.
    fn lay(&self, picture: &Picture) -> Result<Arc<dyn Specimen>> {
        let image = SlideImage::new(
            picture.clone(),
            self.pixel,
            self.layout,
            self.surface,
            &Options::new(),
        )?;
        Ok(Arc::new(image))
    }
}

/// The colours `text` names: HTML hex colours, `#965aaa`, separated by semicolons, as
/// microscope's `colour` setting took them. One at least, and up to [`MOST_COLOURS`];
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) otherwise, naming what is wrong.
pub fn parse_colours(text: &str) -> Result<Vec<[u8; 3]>> {
    let colours = (text.split(';').map(str::trim))
        .filter(|colour| !colour.is_empty())
        .map(parse_colour)
        .collect::<Result<Vec<_>>>()?;
    if colours.is_empty() || colours.len() > MOST_COLOURS {
        return Err(Error::invalid_argument(format!(
            "{} colours: one at least, and {MOST_COLOURS} at most, as `#965aaa; #d278a0`",
            colours.len()
        )));
    }
    Ok(colours)
}

/// The colour `text` is, `#965aaa`.
fn parse_colour(text: &str) -> Result<[u8; 3]> {
    let hex = (text.strip_prefix('#'))
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            Error::invalid_argument(format!(
                "{text:?} isn't a colour: write each as `#` and six hex digits, as `#965aaa`"
            ))
        })?;
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16);
    match (byte(0), byte(2), byte(4)) {
        (Ok(r), Ok(g), Ok(b)) => Ok([r, g, b]),
        // Six hex digits are three bytes.
        _ => Err(Error::internal(format!("{text:?} was taken for a colour"))),
    }
}

/// `colours`, as [`parse_colours`] reads them: `#965aaa; #d278a0`.
pub fn format_colours(colours: &[[u8; 3]]) -> String {
    let each = colours
        .iter()
        .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"));
    each.collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    /// A picture of `w` × `h` pixels, all of `colour`.
    fn plain(w: u32, h: u32, colour: [u8; 3]) -> Picture {
        Picture::new(w, h, colour.repeat((w * h) as usize)).unwrap()
    }

    fn blobs() -> Slide {
        Slide::found(Some(SpecimenConfig::default().build().unwrap())).unwrap()
    }

    #[test]
    fn colours_are_read_as_microscope_wrote_them_and_written_back_alike() {
        let read = parse_colours(" #965aaa; #D278A0 ;#6e78be;").unwrap();
        assert_eq!(read, [[150, 90, 170], [210, 120, 160], [110, 120, 190]]);
        assert_eq!(format_colours(&read), "#965aaa; #d278a0; #6e78be");
        assert_eq!(
            format_colours(&BlobConfig::default().colours),
            "#965aaa; #d278a0; #6e78be; #be96c8"
        );
        for wrong in ["", " ; ", "#96aa", "965aaa", "#96zaaa", "#965aaa, #d278a0"] {
            let e = parse_colours(wrong).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{wrong:?}: {e}");
        }
        let many = vec!["#000000"; MOST_COLOURS + 1].join(";");
        assert!(parse_colours(&many).is_err());
        assert_eq!(parse_colours(&many[8..]).unwrap().len(), MOST_COLOURS);
    }

    #[test]
    fn the_pattern_takes_what_parsing_takes() {
        // The schema's pattern is microscope's, which teta-wot checks a write against before
        // the setter parses it: they agree, so the setter's own refusal is the pattern's.
        let pattern = regex::Regex::new(COLOURS_PATTERN).unwrap();
        for (text, takes) in [
            ("#965aaa", true),
            (" #965aaa ; #D278A0 ;", true),
            ("#965aaa;", true),
            ("#965aaa;#d278a0;#6e78be;#be96c8", true),
            ("", false),
            (" ; ", false),
            ("#965aa", false),
            ("965aaa", false),
            ("#965aaa,#d278a0", false),
            ("#965aaa;;#d278a0", false),
        ] {
            assert_eq!(pattern.is_match(text), takes, "the pattern, {text:?}");
            // Parsing takes empty items between semicolons, which the pattern doesn't.
            if !text.contains(";;") {
                assert_eq!(parse_colours(text).is_ok(), takes, "parsing, {text:?}");
            }
        }
    }

    #[test]
    fn the_slide_is_found_as_the_camera_holds_it() {
        let slide = blobs();
        assert_eq!((slide.kind(), slide.loaded()), (SampleType::Blobs, true));
        assert_eq!(slide.blobs(), &BlobConfig::default());

        let tissue = TissueConfig {
            seed: 11,
            ..TissueConfig::default()
        };
        let held = SpecimenConfig::Tissue(tissue.clone()).build().unwrap();
        let slide = Slide::found(Some(held.clone())).unwrap();
        assert_eq!(slide.kind(), SampleType::Tissue);
        assert_eq!(slide.tissue(), &tissue);
        assert!(
            Arc::ptr_eq(&slide.on_stage().unwrap(), &held),
            "the very same"
        );

        let glass = Slide::found(Some(Arc::new(Glass::default()))).unwrap();
        assert_eq!(glass.kind(), SampleType::Glass);

        // Off the stage: blobs, as they are by default, kept off it.
        let off = Slide::found(None).unwrap();
        assert_eq!((off.kind(), off.loaded()), (SampleType::Blobs, false));
        assert!(off.on_stage().is_none());
        assert_eq!(off.specimen.kind(), Kind::Blobs);
    }

    #[test]
    fn a_picture_the_camera_started_with_is_shown_but_not_laid_again() {
        let image = SlideImage::new(
            plain(40, 30, [40, 200, 60]),
            2.0,
            Layout::Once,
            Surface::FLAT,
            &Options::cpu(),
        )
        .unwrap();
        let mut slide = Slide::found(Some(Arc::new(image))).unwrap();
        assert_eq!(slide.kind(), SampleType::Image);
        assert_eq!((slide.pixel(), slide.layout()), (2.0, Layout::Once));
        let shown = slide.picture().unwrap();
        assert_eq!((shown.width, shown.height, shown.uploaded), (40, 30, false));
        assert_eq!(shown.name, None);
        // As it is, it stays.
        slide.set_picture_lay(2.0, Layout::Once).unwrap();
        let e = slide.set_picture_lay(1.0, Layout::Once).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(slide.pixel(), 2.0, "unchanged");
        // Away and back: the camera's own, again.
        let started = slide.specimen.clone();
        slide.set_kind(SampleType::Glass).unwrap();
        slide.set_kind(SampleType::Image).unwrap();
        assert!(Arc::ptr_eq(&slide.specimen, &started));
    }

    #[test]
    fn each_kind_keeps_its_settings_and_only_the_one_on_the_slide_is_built() {
        let mut slide = blobs();
        slide.set_blobs(|b| b.density = 800.0).unwrap();
        let built = slide.specimen.clone();
        let config = built.as_any().downcast_ref::<Blobs>().unwrap().config();
        assert_eq!(config.density, 800.0);

        // Tissue's settings change, kept, while blobs stay on the slide.
        slide.set_tissue(|t| t.stain.nuclei = 2.0).unwrap();
        assert!(Arc::ptr_eq(&slide.specimen, &built), "the blobs, untouched");
        slide.set_kind(SampleType::Tissue).unwrap();
        let tissue = slide.specimen.as_any().downcast_ref::<Tissue>().unwrap();
        assert_eq!(tissue.config().stain.nuclei, 2.0);
        // Back to the blobs, as they were set.
        slide.set_kind(SampleType::Blobs).unwrap();
        let again = slide.specimen.as_any().downcast_ref::<Blobs>().unwrap();
        assert_eq!(again.config().density, 800.0);
    }

    #[test]
    fn settings_refused_change_nothing() {
        let mut slide = blobs();
        let before = slide.specimen.clone();
        for wrong in [-1.0, 20_001.0, f64::NAN] {
            let e = slide.set_blobs(|b| b.density = wrong).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{wrong}");
        }
        assert_eq!(slide.blobs(), &BlobConfig::default());
        let e = slide.set_tissue(|t| t.stain.eosin = 4.5).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(slide.tissue(), &TissueConfig::default());
        assert!(Arc::ptr_eq(&slide.specimen, &before));
    }

    #[test]
    fn a_picture_must_be_uploaded_before_it_is_chosen() {
        let mut slide = blobs();
        let e = slide.set_kind(SampleType::Image).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert!(e.to_string().contains("upload"), "{e}");
        assert_eq!(slide.kind(), SampleType::Blobs);
        assert!(slide.picture().is_none());
    }

    #[test]
    fn an_upload_lies_on_the_slide_and_is_laid_again_as_asked() {
        let mut slide = blobs();
        slide.set_loaded(false).unwrap();
        slide
            .upload(plain(64, 48, [40, 200, 60]), Some("green.png".into()))
            .unwrap();
        assert_eq!((slide.kind(), slide.loaded()), (SampleType::Image, true));
        let shown = slide.picture().unwrap();
        assert_eq!((shown.width, shown.height), (64, 48));
        assert_eq!(shown.name.as_deref(), Some("green.png"));
        let laid = |slide: &Slide| {
            let image = slide
                .specimen
                .as_any()
                .downcast_ref::<SlideImage>()
                .unwrap();
            (image.size(), image.pixel(), image.layout())
        };
        assert_eq!(
            laid(&slide),
            ((64, 48), DEFAULT_PICTURE_PIXEL_UM, Layout::Repeat)
        );
        slide.set_picture_lay(5.0, Layout::Once).unwrap();
        assert_eq!(laid(&slide), ((64, 48), 5.0, Layout::Once));
        // A pixel too large for the slide is refused, and nothing changes.
        let e = slide.set_picture_lay(1_001.0, Layout::Once).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(laid(&slide), ((64, 48), 5.0, Layout::Once));
        // Laid otherwise while glass lies on the slide, and so when it is chosen again.
        slide.set_kind(SampleType::Glass).unwrap();
        slide.set_picture_lay(3.0, Layout::Repeat).unwrap();
        assert_eq!(slide.specimen.kind(), Kind::Glass);
        slide.set_kind(SampleType::Image).unwrap();
        assert_eq!(laid(&slide), ((64, 48), 3.0, Layout::Repeat));
    }
}
