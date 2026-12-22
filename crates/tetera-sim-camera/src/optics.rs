//! The optics (ADR-0016): the objective the camera images through, as it shapes the field.
//! Its magnification, its numerical aperture and the medium between it and the specimen; the
//! depth of field, which groups the specimen's depths about the focal plane; and the blur of a
//! point away from the focal plane, a Gaussian, drawn exactly while it is small and as three
//! box blurs once it is large, so that a frame far from focus takes no longer than one near it.
//!
//! Ported from Tetera's simulator (`optics.rs`), with microscope's immersion index
//! (`optics.rs`) and its three box blurs (`filters.rs`); the groups' centring on the focal
//! plane is new. Distances are µm on the slide unless they say pixels.

use rayon::prelude::*;
use tetera_core::{Error, Result};
use tetera_hal::objective::Objective;
use tetera_sim_sample::{Depth, LAYER};

/// The light's middle wavelength, µm: green.
pub const WAVELENGTH: f64 = 0.55;

/// The largest blur drawn exactly, a Gaussian's σ in pixels; a larger one is drawn as three
/// box blurs, whose cost doesn't grow with it.
pub const EXACT: f32 = 3.0;

/// The objective, as it shapes the field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Optics {
    /// Its magnification, with the tube lens it was made for.
    pub magnification: f64,
    /// Its numerical aperture: below the immersion index.
    pub numerical_aperture: f64,
    /// The refractive index between it and the specimen: 1 for air, about 1.52 for oil.
    pub immersion_index: f64,
    /// How much darker the field's corners are than its middle, from 0 to 1.
    pub vignetting: f32,
}

impl Default for Optics {
    /// Mitutoyo's 10× M Plan Apo, NA 0.28, dry, the instrument's (the HAL's
    /// `mitutoyo_plan_apo`), its corners 15 % darker, as Tetera's were.
    fn default() -> Self {
        Self::dry(10.0, 0.28)
    }
}

impl Optics {
    /// The most magnification taken.
    pub const MOST_MAGNIFICATION: f64 = 1_000.0;
    /// The immersion indices taken: from air to beyond oil.
    pub const INDICES: std::ops::RangeInclusive<f64> = 1.0..=2.0;

    /// A dry objective of `magnification` and `numerical_aperture`, its corners 15 % darker.
    pub fn dry(magnification: f64, numerical_aperture: f64) -> Self {
        Self {
            magnification,
            numerical_aperture,
            immersion_index: 1.0,
            vignetting: 0.15,
        }
    }

    /// The instrument's objective `objective`, dry as the HAL's are, its corners 15 % darker.
    pub fn of(objective: &Objective) -> Self {
        Self::dry(objective.magnification, objective.numerical_aperture)
    }

    /// Whether they are optics the simulator takes: a magnification above 0 and up to
    /// [`Optics::MOST_MAGNIFICATION`], an immersion index within [`Optics::INDICES`], a
    /// numerical aperture above 0 and below the index, and a vignetting from 0 to 1.
    pub fn check(&self) -> Result<()> {
        let (m, na, n) = (
            self.magnification,
            self.numerical_aperture,
            self.immersion_index,
        );
        let fine = m.is_finite()
            && m > 0.0
            && m <= Self::MOST_MAGNIFICATION
            && Self::INDICES.contains(&n)
            && na.is_finite()
            && na > 0.0
            && na < n
            && (0.0..=1.0).contains(&self.vignetting);
        if !fine {
            return Err(Error::invalid_argument(format!(
                "optics of {m}×, NA {na}, in a medium of index {n}, vignetted {}: a \
                 magnification above 0 and up to {}, an index from {} to {}, an NA above 0 and \
                 below the index, and a vignetting from 0 to 1",
                self.vignetting,
                Self::MOST_MAGNIFICATION,
                Self::INDICES.start(),
                Self::INDICES.end(),
            )));
        }
        Ok(())
    }

    /// The size on the slide of a sensor's pixel `pitch` µm wide, µm.
    pub fn pixel(&self, pitch: f64) -> f64 {
        pitch / self.magnification
    }

    /// The depth of field, µm, on a sensor of pixels `pitch` µm wide: the wave term
    /// `λ n / NA²` and the geometric term `n e / (M NA)`, e the pixel.
    pub fn depth_of_field(&self, pitch: f64) -> f64 {
        let (n, na) = (self.immersion_index, self.numerical_aperture);
        WAVELENGTH * n / (na * na) + n * pitch / (self.magnification * na)
    }

    /// The Airy disc's blur, a Gaussian's σ in µm: `0.21 λ / NA`.
    fn airy(&self) -> f64 {
        0.21 * WAVELENGTH / self.numerical_aperture
    }

    /// The tangent of the half-angle of the cone of light it takes, whose sine is `NA / n`.
    fn spread(&self) -> f64 {
        let sin = (self.numerical_aperture / self.immersion_index).min(0.999);
        sin / (1.0 - sin * sin).sqrt()
    }

    /// The blur of a point `defocus` µm from focus, as a Gaussian's σ in µm: the Airy disc's,
    /// and the defocus's circle of confusion, of radius `|defocus| tan θ`, whose σ is half
    /// its radius, added in quadrature.
    pub fn blur(&self, defocus: f64) -> f64 {
        let circle = defocus.abs() * self.spread();
        self.airy().hypot(circle / 2.0)
    }

    /// The defocus, µm, at which the blur reaches `sigma` pixels of `pixel` µm on the slide:
    /// [`Optics::blur`]'s inverse. 0 for a blur within the Airy disc's own.
    pub fn defocus_for_blur(&self, sigma: f64, pixel: f64) -> f64 {
        let (airy, s) = (self.airy(), sigma * pixel);
        if s <= airy {
            return 0.0;
        }
        2.0 * (s * s - airy * airy).sqrt() / self.spread()
    }
}

/// A group of the specimen's depths that the field takes together, and its blur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthGroup {
    /// Its first layer, from the specimen's lower face: layers are [`LAYER`] µm.
    pub first: u8,
    /// How many layers.
    pub count: u8,
    /// Its blur, a Gaussian's σ in pixels.
    pub sigma: f32,
}

impl DepthGroup {
    /// Its depths, µm above the specimen's lower face.
    pub fn range(&self) -> (f32, f32) {
        (
            f32::from(self.first) * LAYER,
            (f32::from(self.first) + f32::from(self.count)) * LAYER,
        )
    }

    /// Its depths, as the specimen draws them.
    pub fn depth(&self) -> Depth {
        Depth::Layers {
            first: self.first,
            count: self.count,
        }
    }
}

/// The specimen's depth, `thickness` µm, in groups as thick as the depth of field on a
/// sensor of pixels `pitch` µm wide, to whole layers, from its lower face up; each blurred
/// for its middle's distance from `focus` µm above the lower face, in the sensor's pixels.
/// One group is centred on the focal plane as nearly as whole layers and the specimen allow,
/// so that what lies in focus is drawn sharp wherever the plane is in it; the rest go out from
/// it to the faces. None for a specimen of no thickness, such as bare glass.
pub fn depth_groups(optics: &Optics, pitch: f64, focus: f64, thickness: f32) -> Vec<DepthGroup> {
    let layers = (thickness / LAYER).ceil().clamp(0.0, 255.0) as u8;
    if layers == 0 {
        return Vec::new();
    }
    let per = ((optics.depth_of_field(pitch) / f64::from(LAYER)).floor()).clamp(1.0, 255.0) as u8;
    let per = per.min(layers);
    let pixel = optics.pixel(pitch);
    let group = |first: u8, count: u8| {
        let middle = (f64::from(first) + f64::from(count) / 2.0) * f64::from(LAYER);
        DepthGroup {
            first,
            count,
            sigma: (optics.blur(middle - focus) / pixel) as f32,
        }
    };
    let centred = (focus / f64::from(LAYER) - f64::from(per) / 2.0).round();
    let in_focus = centred.clamp(0.0, f64::from(layers - per)) as u8;
    let mut below = Vec::new();
    let mut end = in_focus;
    while end > 0 {
        let count = per.min(end);
        below.push(group(end - count, count));
        end -= count;
    }
    let mut groups: Vec<DepthGroup> = below.into_iter().rev().collect();
    groups.push(group(in_focus, per));
    let mut first = in_focus + per;
    while first < layers {
        let count = per.min(layers - first);
        groups.push(group(first, count));
        first += count;
    }
    groups
}

/// A Gaussian's weights for σ `sigma` pixels, over ±⌈3σ⌉, summing to 1; one weight of 1 for
/// no blur.
pub fn gaussian(sigma: f32) -> Vec<f32> {
    if sigma.is_nan() || sigma < 1e-3 {
        return vec![1.0];
    }
    let radius = (3.0 * sigma).ceil().max(0.0) as i32;
    let raw: Vec<f32> = (-radius..=radius)
        .map(|k| (-((k * k) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = raw.iter().sum();
    raw.into_iter().map(|w| w / sum).collect()
}

/// How far, in pixels, a blur of σ `sigma` reaches each way: past it, it adds nothing.
pub fn reach(sigma: f32) -> u32 {
    if sigma <= EXACT {
        return (gaussian(sigma).len() / 2) as u32;
    }
    box_radii(f64::from(sigma)).iter().sum::<usize>() as u32
}

/// `plane`, `w` × `h` pixels of red, green and blue row by row, blurred as a Gaussian of σ
/// `sigma` pixels would blur it, its edges held: exactly up to [`EXACT`], and past it as
/// three box blurs, whose variances add up to σ².
pub fn blur(plane: &[[f32; 3]], w: u32, h: u32, sigma: f32) -> Vec<[f32; 3]> {
    if sigma <= EXACT {
        separable(plane, w, h, &gaussian(sigma))
    } else {
        boxes(plane, w, h, sigma)
    }
}

/// `plane` blurred by `weights` along its rows, then its columns, held at its edges.
fn separable(plane: &[[f32; 3]], w: u32, h: u32, weights: &[f32]) -> Vec<[f32; 3]> {
    if weights.len() == 1 {
        return plane.to_vec();
    }
    let r = (weights.len() / 2) as i64;
    let (w, h) = (i64::from(w), i64::from(h));
    let pass = |src: &[[f32; 3]], along_rows: bool| -> Vec<[f32; 3]> {
        (0..h * w)
            .into_par_iter()
            .map(|k| {
                let (row, col) = (k / w, k % w);
                let mut s = [0f32; 3];
                for (i, weight) in weights.iter().enumerate() {
                    let d = i as i64 - r;
                    let (c, rr) = if along_rows {
                        ((col + d).clamp(0, w - 1), row)
                    } else {
                        (col, (row + d).clamp(0, h - 1))
                    };
                    let p = src[(rr * w + c) as usize];
                    for (s, p) in s.iter_mut().zip(p) {
                        *s += weight * p;
                    }
                }
                s
            })
            .collect()
    };
    pass(&pass(plane, true), false)
}

/// The radii of three box blurs that together blur about as a Gaussian of σ `sigma`: boxes
/// of two odd widths, chosen so that their variances add up to σ².
fn box_radii(sigma: f64) -> [usize; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let l = lower as f64;
    let narrow = ((12.0 * sigma * sigma - n * l * l - 4.0 * n * l - 3.0 * n) / (-4.0 * l - 4.0))
        .round()
        .clamp(0.0, n) as usize;
    std::array::from_fn(|i| {
        let width = if i < narrow { lower } else { lower + 2 };
        (width as usize - 1) / 2
    })
}

/// `plane` blurred by three boxes for σ `sigma`, along its rows and down its columns.
fn boxes(plane: &[[f32; 3]], w: u32, h: u32, sigma: f32) -> Vec<[f32; 3]> {
    let (w, h) = (w as usize, h as usize);
    let mut out = plane.to_vec();
    let mut scratch = vec![[0f32; 3]; out.len()];
    for radius in box_radii(f64::from(sigma)) {
        box_rows(&out, &mut scratch, w, radius);
        let mut turned = transpose(&scratch, w, h);
        let mut back = vec![[0f32; 3]; turned.len()];
        box_rows(&turned, &mut back, h, radius);
        std::mem::swap(&mut turned, &mut back);
        out = transpose(&turned, h, w);
    }
    out
}

/// A box blur of `radius` along each row of `source`, `w` wide, into `target`; each edge
/// repeats its outermost pixel.
fn box_rows(source: &[[f32; 3]], target: &mut [[f32; 3]], w: usize, radius: usize) {
    let scale = 1.0 / (2 * radius + 1) as f32;
    target
        .par_chunks_mut(w)
        .zip(source.par_chunks(w))
        .for_each(|(out, row)| {
            let at = |x: usize| row[x.min(w - 1)];
            let mut sum = [0f32; 3];
            for (c, s) in sum.iter_mut().enumerate() {
                *s = at(0)[c] * (radius + 1) as f32 + (1..=radius).map(|x| at(x)[c]).sum::<f32>();
            }
            for (x, o) in out.iter_mut().enumerate() {
                let (entering, leaving) = (at(x + radius + 1), at(x.saturating_sub(radius)));
                for c in 0..3 {
                    o[c] = sum[c] * scale;
                    sum[c] += entering[c] - leaving[c];
                }
            }
        });
}

/// `plane`, `w` × `h`, turned about its diagonal: `h` × `w`.
fn transpose(plane: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    (0..w * h)
        .into_par_iter()
        .map(|k| {
            let (row, col) = (k / h, k % h);
            plane[col * w + row]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn optics_are_a_magnification_an_aperture_and_a_medium() {
        for bad in [
            Optics::dry(0.0, 0.5),
            Optics::dry(10.0, 1.0),
            Optics::dry(10.0, 0.0),
            Optics::dry(f64::INFINITY, 0.5),
            Optics::dry(2_000.0, 0.5),
            Optics {
                immersion_index: 0.9,
                ..Optics::dry(10.0, 0.5)
            },
            Optics {
                vignetting: 1.5,
                ..Optics::dry(10.0, 0.5)
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let oil = Optics {
            immersion_index: 1.518,
            ..Optics::dry(100.0, 1.25)
        };
        oil.check().unwrap();
        Optics::default().check().unwrap();
        assert_eq!(Optics::default(), Optics::dry(10.0, 0.28));
        assert!(near(Optics::dry(20.0, 0.42).pixel(2.4), 0.12, 1e-12));
        let mitutoyo = tetera_hal::objective::mitutoyo_plan_apo();
        assert_eq!(Optics::of(&mitutoyo[1]), Optics::default());
    }

    #[test]
    fn the_depth_of_field_groups_the_specimen() {
        let groups =
            |m: f64, na: f64, focus: f64| depth_groups(&Optics::dry(m, na), 2.4, focus, 4.0);
        let counts = |g: &[DepthGroup]| g.iter().map(|d| d.count).collect::<Vec<_>>();
        assert_eq!(counts(&groups(5.0, 0.14, 2.0)), [8], "5×: all in focus");
        assert_eq!(counts(&groups(10.0, 0.28, 2.0)), [8], "10×");
        // At 20×, six layers centred on the focal plane at the section's middle, and one
        // each side of them.
        assert_eq!(counts(&groups(20.0, 0.42, 2.0)), [1, 6, 1], "20×");
        let low = groups(20.0, 0.42, 1.0);
        assert_eq!(
            counts(&low),
            [6, 2],
            "20×, focused low: as low as the section allows"
        );
        assert_eq!(counts(&groups(20.0, 0.42, 50.0)), [2, 6], "20×, far above");
        let middle = |g: &DepthGroup| (g.range().0 + g.range().1) / 2.0;
        assert_eq!(middle(&groups(20.0, 0.42, 2.0)[1]), 2.0);
        assert_eq!(counts(&groups(50.0, 0.55, 2.0)), [3, 3, 2], "50×");
        let fifty = groups(50.0, 0.55, 0.75);
        assert_eq!(fifty[1].range(), (1.5, 3.0));
        assert_eq!(fifty[1].depth(), Depth::Layers { first: 3, count: 3 });
        assert!(
            fifty[0].sigma < fifty[1].sigma && fifty[1].sigma < fifty[2].sigma,
            "blurrier away from focus: {fifty:?}"
        );
        let five = Optics::dry(5.0, 0.14);
        assert!(near(
            f64::from(depth_groups(&five, 2.4, 2.0, 4.0)[0].sigma),
            five.blur(0.0) / 0.48,
            1e-6
        ));
        let o = Optics::dry(50.0, 0.55);
        assert!(near(
            o.depth_of_field(2.4),
            0.55 / 0.3025 + 2.4 / 27.5,
            1e-12
        ));
        assert!(
            depth_groups(&o, 2.4, 0.0, 0.0).is_empty(),
            "bare glass has none"
        );
        assert_eq!(
            counts(&depth_groups(&o, 2.4, 0.0, 0.5)),
            [1],
            "a thin specimen, one layer"
        );
    }

    #[test]
    fn the_blur_grows_with_the_distance_from_focus() {
        let o = Optics::dry(50.0, 0.55);
        assert!(
            near(o.blur(0.0), 0.21 * 0.55 / 0.55, 1e-12),
            "the Airy disc's"
        );
        let mut last = o.blur(0.0);
        for k in 1..20 {
            let b = o.blur(f64::from(k) * 0.25);
            assert!(b > last, "{k}");
            assert_eq!(b, o.blur(-f64::from(k) * 0.25), "the same above and below");
            last = b;
        }
        let circle = 2.0 * 0.55 / (1.0f64 - 0.3025).sqrt();
        assert!(near(
            o.blur(2.0),
            (0.21f64.powi(2) + circle * circle / 4.0).sqrt(),
            1e-12
        ));
        assert!(
            Optics::dry(10.0, 0.28).blur(2.0) < o.blur(2.0),
            "a smaller NA, less defocus"
        );
        // Immersed, the cone is narrower for the same NA, and the depth of field deeper.
        let oil = Optics {
            immersion_index: 1.518,
            ..Optics::dry(100.0, 1.25)
        };
        let half = (1.25f64 / 1.518).asin();
        assert!(near(
            oil.blur(1.0),
            (0.21 * 0.55 / 1.25f64).hypot(half.tan() / 2.0),
            1e-12
        ));
        assert!(near(
            oil.depth_of_field(2.4),
            0.55 * 1.518 / 1.5625 + 1.518 * 2.4 / 125.0,
            1e-12
        ));
        // The defocus for a blur is its inverse, and 0 within the Airy disc.
        let pixel = o.pixel(2.4);
        for sigma in [5.0, 12.0, 48.0] {
            let d = o.defocus_for_blur(sigma, pixel);
            assert!(near(o.blur(d) / pixel, sigma, 1e-9), "{sigma}: {d}");
        }
        assert_eq!(o.defocus_for_blur(0.1, pixel), 0.0);
    }

    #[test]
    fn a_gaussian_sums_to_one_about_its_middle() {
        assert_eq!(gaussian(0.0), [1.0]);
        assert_eq!(gaussian(f32::NAN), [1.0]);
        let w = gaussian(2.0);
        assert_eq!(w.len(), 13);
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert!((0..6).all(|k| w[k] == w[12 - k] && w[k] < w[k + 1]));
        assert!(
            (w[6] / w[8] - 0.5f32.exp()).abs() < 1e-4,
            "e^(k² / 2σ²), k = 2"
        );
        assert_eq!(reach(2.0), 6);
        assert_eq!(reach(0.0), 0);
    }

    /// The variance about the middle of row `row` of `plane`'s green, its values taken as
    /// weights: a point's blur along the row.
    fn spread(plane: &[[f32; 3]], w: usize, row: usize) -> f64 {
        let line = &plane[row * w..][..w];
        let total: f64 = line.iter().map(|p| f64::from(p[1])).sum();
        let mid = (w / 2) as f64;
        line.iter()
            .enumerate()
            .map(|(x, p)| f64::from(p[1]) / total * (x as f64 - mid).powi(2))
            .sum()
    }

    #[test]
    fn three_boxes_blur_as_the_gaussian_and_keep_the_light() {
        // A point in the middle of a 201 × 201 plane: blurred, its spread is σ² each way,
        // within what the boxes' odd widths allow.
        let (w, h) = (201usize, 201usize);
        let mut point = vec![[0f32; 3]; w * h];
        point[100 * w + 100] = [1.0; 3];
        for sigma in [1.0f32, 2.5, 4.0, 9.0, 20.0] {
            let blurred = blur(&point, w as u32, h as u32, sigma);
            let total: f32 = blurred.iter().map(|p| p[1]).sum();
            assert!(
                (total - 1.0).abs() < 1e-3,
                "{sigma}: the light kept, {total}"
            );
            let across = spread(&blurred, w, 100);
            let turned = transpose(&blurred, w, h);
            let down = spread(&turned, h, 100);
            let want = f64::from(sigma).powi(2);
            for (what, got) in [("across", across), ("down", down)] {
                assert!(
                    (got / want - 1.0).abs() < 0.1,
                    "{sigma} {what}: {got} against {want}"
                );
            }
            let peak = blurred[100 * w + 100][1];
            assert!(
                blurred.iter().all(|p| p[1] <= peak + 1e-6),
                "{sigma}: highest in the middle"
            );
        }
        // An even plane stays even, at its edges too.
        let even = vec![[0.5f32, 0.25, 1.0]; 37 * 23];
        for sigma in [0.0f32, 1.5, 6.0] {
            for p in blur(&even, 37, 23, sigma) {
                for (c, v) in p.iter().enumerate() {
                    assert!((v - even[0][c]).abs() < 1e-5, "{sigma}: {p:?}");
                }
            }
        }
        assert!(reach(20.0) >= 55 && reach(20.0) <= 65, "{}", reach(20.0));
    }

    #[test]
    fn the_boxes_variances_add_up_to_sigma_squared() {
        for sigma in [3.5f64, 5.0, 12.0, 48.0] {
            let radii = box_radii(sigma);
            let variance: f64 = radii
                .iter()
                .map(|&r| {
                    let width = (2 * r + 1) as f64;
                    (width * width - 1.0) / 12.0
                })
                .sum();
            assert!(
                (variance / (sigma * sigma) - 1.0).abs() < 0.1,
                "{sigma}: {radii:?}, {variance}"
            );
        }
    }
}
