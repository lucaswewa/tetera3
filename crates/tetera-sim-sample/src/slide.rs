//! A picture laid on the slide: a PNG, JPEG or TIFF image, its pixels a given size on the
//! slide, centred on the origin, and repeated across the slide or lying once on glass.
//! Ported from microscope's simulator: copies halved again and again (mip levels) stand in
//! at low magnification, so a pixel shows the average of what it covers, and each point is
//! sampled between the four pixels around it. Here they are averaged and sampled in linear
//! light, and what a picture leaves transparent is glass.

use crate::colour;
use crate::specimen::{
    Area, Kind, LEAST_PIXEL, Nucleus, Patch, REACH, Specimen, THIN, Transmittance, View,
};
use crate::surface::Surface;
use crate::tiles::{CacheStats, Options, Tiles};
use image::{ImageReader, Limits};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::io::{BufRead, Cursor, Seek};
use std::path::{Path, PathBuf};
use tetera_core::{Error, PointUm, Result};

/// The most pixels a picture may hold: 2²⁵, 8192 × 4096.
pub const MOST_PICTURE_PIXELS: u64 = 1 << 25;

/// The longest side a picture's file may give, pixels.
pub const MOST_SIDE: u32 = 1 << 16;

/// The most bytes decoding a picture may take, before it is made 8-bit sRGB.
const MOST_DECODED_BYTES: u64 = 512 << 20;

/// The largest side of a picture's pixel on the slide, µm.
pub const MOST_PICTURE_PIXEL: f64 = 1_000.0;

/// How a picture lies on the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// Side by side across the whole slide, one centred on the origin: endless.
    #[default]
    Repeat,
    /// Once, centred on the origin, with clear glass all round it.
    Once,
}

/// What a [`SlideImage`] is: the picture in a file, laid on the slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlideConfig {
    /// The picture's file: PNG, JPEG or TIFF.
    pub path: PathBuf,
    /// Its pixels' side on the slide, µm.
    pub pixel: f64,
    /// Whether it repeats across the slide, or lies once on glass.
    #[serde(default)]
    pub layout: Layout,
    /// The surface it lies on.
    #[serde(default)]
    pub surface: Surface,
}

/// A picture: its pixels as 8-bit sRGB, red, green and blue, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Picture {
    /// `width` × `height` pixels, `rgb` holding three bytes for each: some pixels, and no
    /// more than [`MOST_PICTURE_PIXELS`].
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Result<Self> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > MOST_PICTURE_PIXELS {
            return Err(Error::invalid_argument(format!(
                "a picture of {width} × {height} pixels: some, and at most {MOST_PICTURE_PIXELS}"
            )));
        }
        if rgb.len() as u64 != 3 * pixels {
            return Err(Error::invalid_argument(format!(
                "a picture of {width} × {height} pixels in {} bytes: three for each pixel",
                rgb.len()
            )));
        }
        Ok(Self { width, height, rgb })
    }

    /// The picture in the file at `path`: PNG, JPEG or TIFF, by what it holds.
    pub fn open(path: &Path) -> Result<Self> {
        let what = format!("the picture {}", path.display());
        let reader = ImageReader::open(path).map_err(|e| {
            let error = match e.kind() {
                std::io::ErrorKind::NotFound => Error::not_found(format!("{what} isn't there")),
                _ => Error::invalid_argument(format!("{what} can't be read: {e}")),
            };
            error.with_source(e)
        })?;
        read(reader, &what)
    }

    /// The picture a file's bytes hold: PNG, JPEG or TIFF.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        read(ImageReader::new(Cursor::new(bytes)), "the picture")
    }

    /// Its width, pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Its height, pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Its pixels, red, green and blue, row by row.
    pub fn rgb(&self) -> &[u8] {
        &self.rgb
    }

    /// Pixel (`x`, `y`).
    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let k = 3 * (y as usize * self.width as usize + x as usize);
        [self.rgb[k], self.rgb[k + 1], self.rgb[k + 2]]
    }
}

/// The picture `reader` holds, as `what`: decoded within limits, and laid over glass where it
/// is transparent.
fn read<R: BufRead + Seek>(reader: ImageReader<R>, what: &str) -> Result<Picture> {
    let mut reader = reader.with_guessed_format().map_err(|e| {
        Error::invalid_argument(format!("{what} can't be read: {e}")).with_source(e)
    })?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MOST_SIDE);
    limits.max_image_height = Some(MOST_SIDE);
    limits.max_alloc = Some(MOST_DECODED_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|e| {
        Error::invalid_argument(format!("{what} can't be decoded: {e}")).with_source(e)
    })?;
    let (width, height) = (decoded.width(), decoded.height());
    if u64::from(width) * u64::from(height) > MOST_PICTURE_PIXELS {
        return Err(Error::invalid_argument(format!(
            "{what} has {width} × {height} pixels: at most {MOST_PICTURE_PIXELS}"
        )));
    }
    let rgba = decoded.into_rgba8();
    let rgb = rgba
        .as_raw()
        .par_chunks_exact(4)
        .flat_map_iter(|p| {
            if p[3] == u8::MAX {
                return [p[0], p[1], p[2]];
            }
            // Over glass: what it lets through where it is, and all the light where it isn't.
            let a = f32::from(p[3]) / 255.0;
            std::array::from_fn(|c| colour::encode(colour::decode(p[c]) * a + (1.0 - a)))
        })
        .collect();
    Picture::new(width, height, rgb)
}

/// One of a picture's mip levels: its pixels as 8-bit sRGB.
#[derive(Debug)]
struct Level {
    width: u32,
    height: u32,
    rgb: Vec<[u8; 3]>,
}

impl Level {
    /// Pixel (`x`, `y`).
    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        self.rgb[y as usize * self.width as usize + x as usize]
    }

    /// It at half its size, rounded up: each pixel the average, in linear light, of the two
    /// by two it covers, its edge's pixels counted again where it has none beyond.
    fn halve(&self) -> Level {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let rgb = (0..height)
            .into_par_iter()
            .flat_map_iter(|y| {
                (0..width).map(move |x| {
                    let at = |dx: u32, dy: u32| {
                        self.at(
                            (2 * x + dx).min(self.width - 1),
                            (2 * y + dy).min(self.height - 1),
                        )
                    };
                    let corners = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    std::array::from_fn(|c| {
                        let sum: f32 = corners.iter().map(|p| colour::decode(p[c])).sum();
                        colour::encode(sum / 4.0)
                    })
                })
            })
            .collect();
        Level { width, height, rgb }
    }
}

/// A picture laid on the slide (see the module's description).
#[derive(Debug)]
pub struct SlideImage {
    /// The picture, then copies of it halved again and again, to a pixel.
    levels: Vec<Level>,
    /// The side of the picture's pixels on the slide, µm.
    pixel: f64,
    layout: Layout,
    surface: Surface,
    tiles: Tiles,
}

impl SlideImage {
    /// The picture `config` names, laid as it says, with the default cache and renderer.
    pub fn open(config: &SlideConfig) -> Result<Self> {
        Self::open_with(config, &Options::new())
    }

    /// The picture `config` names, laid as it says, its tiles kept and drawn as `options`
    /// says.
    pub fn open_with(config: &SlideConfig, options: &Options) -> Result<Self> {
        let picture = Picture::open(&config.path)?;
        Self::new(
            picture,
            config.pixel,
            config.layout,
            config.surface,
            options,
        )
    }

    /// `picture`, its pixels `pixel` µm across on the slide, laid as `layout` says, on
    /// `surface`, its tiles kept and drawn as `options` says.
    pub fn new(
        picture: Picture,
        pixel: f64,
        layout: Layout,
        surface: Surface,
        options: &Options,
    ) -> Result<Self> {
        let widest = f64::from(picture.width.max(picture.height)) * pixel;
        if !(pixel.is_finite() && (LEAST_PIXEL..=MOST_PICTURE_PIXEL).contains(&pixel))
            || widest / 2.0 > REACH
        {
            return Err(Error::invalid_argument(format!(
                "a picture of {} × {} pixels of {pixel} µm: pixels from {LEAST_PIXEL} to {MOST_PICTURE_PIXEL} µm, and the picture within {REACH} µm of the slide's origin",
                picture.width, picture.height
            )));
        }
        surface.check()?;
        let rgb = picture.rgb.as_chunks::<3>().0.to_vec();
        let mut levels = vec![Level {
            width: picture.width,
            height: picture.height,
            rgb,
        }];
        loop {
            let last = levels.last().expect("the picture");
            if last.width <= 1 && last.height <= 1 {
                break;
            }
            let halved = last.halve();
            levels.push(halved);
        }
        Ok(Self {
            levels,
            pixel,
            layout,
            surface,
            tiles: Tiles::new(options)?,
        })
    }

    /// The picture's size, pixels: width, height.
    pub fn size(&self) -> (u32, u32) {
        (self.levels[0].width, self.levels[0].height)
    }

    /// The side of its pixels on the slide, µm.
    pub fn pixel(&self) -> f64 {
        self.pixel
    }

    /// How it lies on the slide.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Where the picture lies, centred on the origin: if it repeats, the copy there.
    pub fn extent(&self) -> Area {
        let (w, h) = self.size();
        let (half_w, half_h) = (
            f64::from(w) * self.pixel / 2.0,
            f64::from(h) * self.pixel / 2.0,
        );
        Area::new(PointUm::new(-half_w, -half_h), PointUm::new(half_w, half_h))
    }

    /// How many mip levels it has: the picture's, then each halved, to a pixel.
    pub fn levels(&self) -> usize {
        self.levels.len()
    }

    /// The light that passes the point at (`x`, `y`) µm, sampled from mip level `m`.
    fn sample(&self, m: usize, x: f64, y: f64) -> [f32; 3] {
        let extent = self.extent();
        let (width, height) = (extent.max.x - extent.min.x, extent.max.y - extent.min.y);
        let (mut u, mut v) = (x - extent.min.x, y - extent.min.y);
        match self.layout {
            Layout::Once => {
                if !(0.0..width).contains(&u) || !(0.0..height).contains(&v) {
                    return [1.0; 3];
                }
            }
            Layout::Repeat => {
                u = u.rem_euclid(width);
                v = v.rem_euclid(height);
            }
        }
        let scale = self.pixel * f64::from(1u32 << m);
        bilinear(
            &self.levels[m],
            u / scale - 0.5,
            v / scale - 0.5,
            self.layout == Layout::Repeat,
        )
    }

    /// The mip level with the largest pixels no larger than `pixel` µm, or the picture's.
    fn level_for(&self, pixel: f64) -> usize {
        let coarsest = (self.levels.len() - 1) as f64;
        (pixel / self.pixel * (1.0 + 1e-9))
            .log2()
            .floor()
            .clamp(0.0, coarsest) as usize
    }
}

/// `level` at (`u`, `v`), in its pixels from its first pixel's centre, in linear light between
/// the four pixels around it: its edges extended, or wrapped round if it repeats.
fn bilinear(level: &Level, u: f64, v: f64, wrap: bool) -> [f32; 3] {
    let (w, h) = (i64::from(level.width), i64::from(level.height));
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = ((u - x0) as f32, (v - y0) as f32);
    let index = |k: i64, n: i64| {
        if wrap {
            k.rem_euclid(n)
        } else {
            k.clamp(0, n - 1)
        }
    };
    let at = |dx: i64, dy: i64| {
        let (x, y) = (index(x0 as i64 + dx, w), index(y0 as i64 + dy, h));
        level.rgb[(y * w + x) as usize].map(colour::decode)
    };
    let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    std::array::from_fn(|k| {
        let top = a[k] + (b[k] - a[k]) * fx;
        let bottom = c[k] + (d[k] - c[k]) * fx;
        top + (bottom - top) * fy
    })
}

impl Specimen for SlideImage {
    fn kind(&self) -> Kind {
        Kind::Image
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        self.tiles.render(self, view)
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        patch.check()?;
        let (width, height) = patch.size;
        let share = patch.depth.share(THIN);
        if share == 0.0 {
            return Ok(Transmittance::clear(width, height));
        }
        let pixel = patch.pixel();
        let m = self.level_for(pixel);
        let rgb = (0..height)
            .into_par_iter()
            .flat_map_iter(|row| {
                let y = ((patch.first.1 + i64::from(row)) as f64 + 0.5) * pixel;
                (0..width).map(move |col| {
                    let x = ((patch.first.0 + i64::from(col)) as f64 + 0.5) * pixel;
                    let t = self.sample(m, x, y);
                    if share < 1.0 {
                        t.map(|v| v.powf(share))
                    } else {
                        t
                    }
                })
            })
            .collect();
        Ok(Transmittance { width, height, rgb })
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        area.check()?;
        Ok(Vec::new())
    }

    fn tissue(&self, at: PointUm) -> f32 {
        match self.layout {
            Layout::Repeat => 1.0,
            Layout::Once if self.extent().contains(at) => 1.0,
            Layout::Once => 0.0,
        }
    }

    fn surface(&self) -> Surface {
        self.surface
    }

    fn thickness(&self, _: PointUm) -> f32 {
        THIN
    }

    fn cache(&self) -> CacheStats {
        self.tiles.stats()
    }

    fn renderer(&self) -> Option<&str> {
        self.tiles.renderer()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specimen::Depth;
    use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
    use tetera_core::ErrorKind;

    fn picture(image: &RgbImage) -> Picture {
        Picture::new(image.width(), image.height(), image.as_raw().clone()).unwrap()
    }

    fn slide(image: &RgbImage, pixel: f64, layout: Layout) -> SlideImage {
        SlideImage::new(
            picture(image),
            pixel,
            layout,
            Surface::FLAT,
            &Options::cpu(),
        )
        .unwrap()
    }

    fn srgb(t: &Transmittance, x: u32, y: u32) -> [u8; 3] {
        colour::srgb8(t.at(x, y))
    }

    fn worst(a: [u8; 3], b: [u8; 3]) -> u8 {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap_or(0)
    }

    /// 40 × 20 pixels, a ramp each way, as microscope's test has it.
    fn ramp() -> RgbImage {
        RgbImage::from_fn(40, 20, |x, y| {
            image::Rgb([(x * 6) as u8, (y * 12) as u8, 100])
        })
    }

    /// A view of the picture on level 4's pixels, 0.64 µm, as it lies on them.
    const P: f64 = 0.64;

    fn on_its_pixels(image: &RgbImage) -> View {
        let (w, h) = (image.width(), image.height());
        View::new(
            PointUm::new(-f64::from(w) * P / 2.0, -f64::from(h) * P / 2.0),
            w,
            h,
            P,
        )
    }

    #[test]
    fn a_picture_on_a_levels_pixels_is_drawn_as_it_is() {
        let image = ramp();
        let s = slide(&image, P, Layout::Once);
        let view = on_its_pixels(&image);
        let drawn = s.render(&view).unwrap();
        for (x, y, pixel) in image.enumerate_pixels() {
            assert_eq!(srgb(&drawn, x, y), pixel.0, "({x}, {y})");
        }
        assert_eq!(s.extent(), view.area());
        assert_eq!(
            (s.size(), s.pixel(), s.layout()),
            ((40, 20), P, Layout::Once)
        );
    }

    #[test]
    fn a_coarser_view_is_the_average_in_linear_light_of_what_it_covers() {
        // Every fourth column lit: sampling between columns would miss them all, and
        // averaging their sRGB, not their light, would give 64.
        let columns = RgbImage::from_fn(64, 32, |x, _| {
            image::Rgb([if x % 4 == 0 { 255 } else { 0 }; 3])
        });
        let s = slide(&columns, 0.32, Layout::Repeat);
        // Pixels of four: level 5's 1.28 µm, from the third mip level's.
        let coarse = s
            .render(&View::new(PointUm::new(0.0, 0.0), 16, 8, 1.28))
            .unwrap();
        for t in &coarse.rgb {
            assert!(t.iter().all(|v| (v - 0.25).abs() < 3e-3), "{t:?}");
        }
        assert_eq!(colour::srgb8([0.25; 3]), [137; 3]);
    }

    #[test]
    fn a_picture_off_the_levels_pixels_is_drawn_within_a_few_steps() {
        // Microscope's ramp at its own 2 µm, and four times coarser: within a few steps of
        // the picture, and of each four by four's average in light, away from its edge,
        // where glass bleeds in.
        let image = ramp();
        let s = slide(&image, 2.0, Layout::Once);
        let drawn = s
            .render(&View::new(PointUm::new(-40.0, -20.0), 40, 20, 2.0))
            .unwrap();
        for y in 1..19 {
            for x in 1..39 {
                let (got, want) = (srgb(&drawn, x, y), image.get_pixel(x, y).0);
                assert!(
                    worst(got, want) <= 3,
                    "({x}, {y}): {got:?} against {want:?}"
                );
            }
        }
        let coarse = s
            .render(&View::new(PointUm::new(-40.0, -20.0), 10, 5, 8.0))
            .unwrap();
        for y in 1..4 {
            for x in 1..9 {
                let mean: [f32; 3] = std::array::from_fn(|c| {
                    (0..16)
                        .map(|i| colour::decode(image.get_pixel(4 * x + i % 4, 4 * y + i / 4).0[c]))
                        .sum::<f32>()
                        / 16.0
                });
                let (got, want) = (srgb(&coarse, x, y), colour::srgb8(mean));
                assert!(
                    worst(got, want) <= 4,
                    "({x}, {y}): {got:?} against {want:?}"
                );
            }
        }
        // Around it, clear glass.
        let around = s
            .render(&View::new(PointUm::new(-60.0, -20.0), 5, 1, 2.0))
            .unwrap();
        assert_eq!(around.at(0, 0), [1.0; 3]);
    }

    #[test]
    fn pictures_load_from_png_jpeg_and_tiff_files() {
        let image = RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 16) as u8, 60])
        });
        let folder =
            std::env::temp_dir().join(format!("tetera-sim-sample-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let view = on_its_pixels(&image);
        let mut found = Vec::new();
        for (name, tolerance) in [("a.png", 0), ("a.tiff", 0), ("a.jpg", 16)] {
            let path = folder.join(name);
            image.save(&path).unwrap();
            let config = SlideConfig {
                path,
                pixel: P,
                layout: Layout::Once,
                surface: Surface::FLAT,
            };
            let drawn =
                SlideImage::open_with(&config, &Options::cpu()).and_then(|s| s.render(&view));
            found.push((name, tolerance, drawn));
        }
        std::fs::remove_dir_all(&folder).unwrap();
        for (name, tolerance, drawn) in found {
            let drawn = drawn.unwrap();
            let most = image
                .enumerate_pixels()
                .map(|(x, y, p)| worst(srgb(&drawn, x, y), p.0))
                .max();
            assert!(most <= Some(tolerance), "{name}: {most:?}");
        }
    }

    #[test]
    fn a_picture_repeats_or_lies_once_on_glass() {
        let image = ramp();
        let repeating = slide(&image, P, Layout::Repeat);
        let view = View::new(PointUm::new(-3.0, 2.0), 30, 12, P);
        let here = repeating.render(&view).unwrap();
        let (w, h) = (40.0 * P, 20.0 * P);
        let there = repeating
            .render(&View::new(
                PointUm::new(-3.0 + 2.0 * w, 2.0 - 3.0 * h),
                30,
                12,
                P,
            ))
            .unwrap();
        for (a, b) in here.rgb.iter().zip(&there.rgb) {
            assert!(
                a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5),
                "{a:?} against {b:?}"
            );
        }
        assert_eq!(repeating.tissue(PointUm::new(1e5, -1e5)), 1.0);
        let lone = slide(&image, P, Layout::Once);
        let beyond = View::new(PointUm::new(w / 2.0 + P, 0.0), 8, 8, P);
        assert_eq!(lone.render(&beyond).unwrap(), Transmittance::clear(8, 8));
        assert_eq!(lone.tissue(PointUm::new(w / 2.0 + 1.0, 0.0)), 0.0);
        assert_eq!(lone.tissue(PointUm::new(0.0, 0.0)), 1.0);
    }

    #[test]
    fn where_a_picture_is_transparent_it_is_glass() {
        let image = RgbaImage::from_fn(3, 1, |x, _| {
            image::Rgba([0, 0, 0, [255, 128, 0][x as usize]])
        });
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let picture = Picture::decode(png.get_ref()).unwrap();
        // Half the light where half of it passes black.
        assert_eq!(picture.at(0, 0), [0; 3]);
        assert_eq!(picture.at(1, 0), [colour::encode(1.0 - 128.0 / 255.0); 3]);
        assert_eq!(picture.at(2, 0), [255; 3]);
        assert_eq!(
            (picture.width(), picture.height(), picture.rgb().len()),
            (3, 1, 9)
        );
    }

    #[test]
    fn its_levels_halve_to_a_pixel_in_linear_light() {
        let image = RgbImage::from_fn(5, 3, |x, _| {
            image::Rgb([if x % 2 == 0 { 255 } else { 0 }; 3])
        });
        let s = slide(&image, P, Layout::Once);
        assert_eq!(s.levels(), 4, "5 × 3, 3 × 2, 2 × 1, 1 × 1");
        // Half the light, not half the sRGB value.
        assert_eq!(s.levels[1].at(0, 0), [188; 3]);
        // The last column is counted again where it has none beyond.
        assert_eq!(s.levels[1].at(2, 0), [255; 3]);
        assert_eq!(s.level_for(P), 0);
        assert_eq!(s.level_for(2.0 * P), 1);
        assert_eq!(s.level_for(3.9 * P), 1);
        assert_eq!(s.level_for(P / 4.0), 0);
        assert_eq!(s.level_for(1e9), 3);
    }

    #[test]
    fn a_picture_lies_in_the_first_layer_with_no_nuclei() {
        let s = slide(&ramp(), P, Layout::Repeat);
        let view = View::new(PointUm::new(0.0, 0.0), 8, 8, P);
        assert_eq!(
            s.render(&view.at(Depth::Layers { first: 1, count: 4 }))
                .unwrap(),
            Transmittance::clear(8, 8)
        );
        assert_eq!(
            s.render(&view.at(Depth::Layers { first: 0, count: 1 }))
                .unwrap(),
            s.render(&view).unwrap()
        );
        let area = Area::new(PointUm::new(-10.0, -10.0), PointUm::new(10.0, 10.0));
        assert!(s.nuclei(&area).unwrap().is_empty());
        assert!(s.nuclei(&Area::new(area.max, area.min)).is_err());
        assert_eq!(s.thickness(PointUm::new(0.0, 0.0)), THIN);
        assert_eq!(s.kind(), Kind::Image);
    }

    /// CRC-32, as PNG's chunks carry it.
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// A PNG whose header says it is `width` × `height`, with a pixel's data.
    fn claiming(width: u32, height: u32) -> Vec<u8> {
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::new(1, 1))
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let mut bytes = png.into_inner();
        assert_eq!(&bytes[12..16], b"IHDR");
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        let crc = crc32(&bytes[12..29]);
        bytes[29..33].copy_from_slice(&crc.to_be_bytes());
        bytes
    }

    #[test]
    fn a_picture_too_large_or_not_one_is_refused() {
        assert!(
            Picture::decode(&claiming(1, 1)).is_ok(),
            "the header's CRC is right"
        );
        // Refused by the decoder's limits, from the header alone, before a byte is made for
        // its pixels: too wide, too tall, and too large to hold.
        for (width, height) in [(70_000, 1), (1, 70_000), (30_000, 30_000)] {
            let e = Picture::decode(&claiming(width, height)).unwrap_err();
            assert_eq!(
                e.kind(),
                ErrorKind::InvalidArgument,
                "{width} × {height}: {e}"
            );
            let source =
                std::error::Error::source(&e).and_then(|s| s.downcast_ref::<image::ImageError>());
            assert!(
                matches!(source, Some(image::ImageError::Limits(_))),
                "{width} × {height}: {source:?}"
            );
        }
        let e = Picture::decode(b"not a picture at all").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let missing = std::env::temp_dir().join("tetera-sim-sample-no-such-picture.png");
        assert_eq!(
            Picture::open(&missing).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        for (width, height, bytes) in [(0, 4, 0), (1 << 16, 1 << 10, 0), (2, 2, 11)] {
            let e = Picture::new(width, height, vec![0; bytes]).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{width} × {height}");
        }
        let image = ramp();
        for pixel in [0.0, LEAST_PIXEL / 2.0, MOST_PICTURE_PIXEL * 2.0, f64::NAN] {
            let made = SlideImage::new(
                picture(&image),
                pixel,
                Layout::Once,
                Surface::FLAT,
                &Options::cpu(),
            );
            assert!(made.is_err(), "{pixel}");
        }
        let long = Picture::new(10_000, 1, vec![0; 30_000]).unwrap();
        let made = SlideImage::new(
            long,
            MOST_PICTURE_PIXEL,
            Layout::Once,
            Surface::FLAT,
            &Options::cpu(),
        );
        assert!(made.is_err(), "10 m long");
        let tilted = Surface {
            tilt: [f64::INFINITY, 0.0],
            ..Surface::FLAT
        };
        assert!(
            SlideImage::new(picture(&image), P, Layout::Once, tilted, &Options::cpu()).is_err()
        );
    }
}
