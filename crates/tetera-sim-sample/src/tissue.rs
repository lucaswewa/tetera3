//! A section of tissue stained with haematoxylin and eosin: Tetera's model ([`crate::he`]),
//! drawn in tiles by [`crate::render`], with its nuclei, its outline and its thickness as the
//! ground truth.

use crate::he::{HeNucleus, HeSample, Piece, Pieces, SectionConfig, Stain};
use crate::render;
use crate::specimen::{Area, Kind, Nucleus, Patch, Specimen, Transmittance, View};
use crate::surface::Surface;
use crate::tiles::{CacheStats, Options, Tiles};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use tetera_core::{PointUm, Result};

/// What a [`Tissue`] is: the section the model draws from its seed, cut, laid and stained as
/// this says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TissueConfig {
    /// The same seed draws the same section.
    pub seed: u64,
    /// Its thickness, µm: 3 to 5.
    pub thickness: f32,
    /// The surface its lower face lies on.
    pub surface: Surface,
    /// Whether it lies folded in places, doubled there.
    pub folds: bool,
    /// The pieces it is in, as a slide holds a section's pieces apart: at most
    /// [`crate::he::MOST_PIECES`], or none, for a section over the whole slide.
    pub pieces: Vec<Piece>,
    /// How strongly it is stained, and how many nuclei it holds.
    pub stain: Stain,
}

impl Default for TissueConfig {
    /// Tetera's own section: seed 7, 4 µm thick, flat, unfolded, over the whole slide, and
    /// stained as the model has it.
    fn default() -> Self {
        let section = SectionConfig::default();
        Self {
            seed: 7,
            thickness: section.thickness,
            surface: section.surface,
            folds: section.folds,
            pieces: Vec::new(),
            stain: Stain::MODEL,
        }
    }
}

impl TissueConfig {
    /// The model's sample, if this is one it draws.
    pub fn sample(&self) -> Result<HeSample> {
        let section = SectionConfig {
            thickness: self.thickness,
            surface: self.surface,
            folds: self.folds,
            pieces: Pieces::new(&self.pieces)?,
        };
        HeSample::new(self.seed, section)?.stained(self.stain)
    }
}

/// A section of stained tissue on the slide.
#[derive(Debug)]
pub struct Tissue {
    config: TissueConfig,
    sample: HeSample,
    tiles: Tiles,
}

impl Tissue {
    /// The section `config` describes, with the default cache and renderer.
    pub fn new(config: TissueConfig) -> Result<Self> {
        Self::with(config, &Options::new())
    }

    /// The section `config` describes, its tiles kept and drawn as `options` says.
    pub fn with(config: TissueConfig, options: &Options) -> Result<Self> {
        let sample = config.sample()?;
        Ok(Self {
            config,
            sample,
            tiles: Tiles::new(options)?,
        })
    }

    /// What it is.
    pub fn config(&self) -> &TissueConfig {
        &self.config
    }

    /// The model it draws, which a renderer draws too.
    pub fn sample(&self) -> &HeSample {
        &self.sample
    }
}

impl From<&HeNucleus> for Nucleus {
    fn from(n: &HeNucleus) -> Self {
        Nucleus {
            centre: PointUm::new(n.centre.0, n.centre.1),
            depth: n.depth,
            axes: n.axes,
            angle: n.angle,
        }
    }
}

impl Specimen for Tissue {
    fn kind(&self) -> Kind {
        Kind::Tissue
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        self.tiles.render(self, view)
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        let drawn = render::draw(&self.sample, patch)?;
        Ok(Transmittance {
            width: drawn.width,
            height: drawn.height,
            rgb: drawn.transmittance(),
        })
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        area.check()?;
        let found = self
            .sample
            .nuclei(area.min.x, area.min.y, area.max.x, area.max.y);
        Ok(found.iter().map(Nucleus::from).collect())
    }

    fn tissue(&self, at: PointUm) -> f32 {
        self.sample.tissue(at.x, at.y)
    }

    fn surface(&self) -> Surface {
        self.config.surface
    }

    fn thickness(&self, at: PointUm) -> f32 {
        self.sample.thickness(at.x, at.y)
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
    use crate::tiles::{FINEST, TileKey};

    fn tissue() -> Tissue {
        Tissue::with(TissueConfig::default(), &Options::cpu()).unwrap()
    }

    /// Somewhere with tissue in it, for the default seed: Tetera's.
    const TISSUE: PointUm = PointUm::new(1_000.0, 1_000.0);

    #[test]
    fn its_default_is_teteras_section() {
        let config = TissueConfig::default();
        let sample = config.sample().unwrap();
        assert_eq!(sample, HeSample::new(7, SectionConfig::default()).unwrap());
        assert_eq!(sample.stain(), Stain::MODEL);
    }

    #[test]
    fn a_section_the_model_doesnt_draw_is_refused() {
        let bad = [
            TissueConfig {
                thickness: 6.0,
                ..TissueConfig::default()
            },
            TissueConfig {
                pieces: vec![
                    Piece {
                        centre: [0.0, 0.0],
                        radii: [1_000.0, 1_000.0]
                    };
                    5
                ],
                ..TissueConfig::default()
            },
            TissueConfig {
                pieces: vec![Piece {
                    centre: [0.0, 0.0],
                    radii: [10.0, 1_000.0],
                }],
                ..TissueConfig::default()
            },
            TissueConfig {
                stain: Stain {
                    nuclei: 5.0,
                    ..Stain::MODEL
                },
                ..TissueConfig::default()
            },
            TissueConfig {
                surface: Surface {
                    tilt: [f64::NAN, 0.0],
                    ..Surface::FLAT
                },
                ..TissueConfig::default()
            },
        ];
        for config in bad {
            assert!(Tissue::new(config.clone()).is_err(), "{config:?}");
        }
    }

    #[test]
    fn a_patch_is_the_models_render_of_it_to_the_bit() {
        let t = tissue();
        let p = FINEST * 4.0;
        let patch = Patch {
            level: 2,
            first: (6_250, 6_250),
            size: (24, 16),
            depth: Depth::Whole,
        };
        let drawn = t.draw(&patch).unwrap();
        let region = render::Region {
            origin: (6_250.0 * p, 6_250.0 * p),
            width: 24,
            height: 16,
            pixel: p,
            depth: render::Span::Whole,
        };
        let rendered = render::render(t.sample(), &region).unwrap();
        assert_eq!(drawn.rgb, rendered.transmittance());
        assert!(drawn.rgb.iter().any(|p| p[1] < 0.95), "stained there");
    }

    #[test]
    fn its_tiles_meet_without_a_seam() {
        let t = tissue();
        // Two tiles' worth of level 0 across, as one patch and as two.
        let key = TileKey {
            level: 0,
            column: 97,
            row: 97,
            depth: Depth::Whole,
        };
        let band = |first: (i64, i64), size| Patch {
            level: 0,
            first,
            size,
            depth: Depth::Whole,
        };
        let first = key.patch().first;
        // The last rows of one tile and the first of the next, each drawn on its own.
        let left = t.draw(&band((first.0 + 248, first.1), (8, 8))).unwrap();
        let right = t.draw(&band((first.0 + 256, first.1), (8, 8))).unwrap();
        let both = t.draw(&band((first.0 + 248, first.1), (16, 8))).unwrap();
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(both.at(x, y), left.at(x, y));
                assert_eq!(both.at(x + 8, y), right.at(x, y));
            }
        }
    }

    #[test]
    fn its_nuclei_are_the_models() {
        let t = tissue();
        let area = Area::new(TISSUE, PointUm::new(TISSUE.x + 200.0, TISSUE.y + 100.0));
        let nuclei = t.nuclei(&area).unwrap();
        let model = t.sample().nuclei(1_000.0, 1_000.0, 1_200.0, 1_100.0);
        assert!(nuclei.len() > 20, "{}", nuclei.len());
        assert_eq!(nuclei.len(), model.len());
        for (n, m) in nuclei.iter().zip(&model) {
            assert_eq!(*n, Nucleus::from(m));
            assert!(area.contains(n.centre));
            assert!((0.0..4.0).contains(&n.depth));
        }
        let wide = Area::new(PointUm::new(0.0, 0.0), PointUm::new(20_000.0, 10_000.0));
        assert!(t.nuclei(&wide).is_err(), "200 mm² at once");
    }

    #[test]
    fn its_truth_is_the_models() {
        let t = tissue();
        for at in [
            TISSUE,
            PointUm::new(2_480.0, 10.0),
            PointUm::new(-500.0, 7_000.0),
        ] {
            assert_eq!(t.tissue(at), t.sample().tissue(at.x, at.y));
            assert_eq!(t.thickness(at), 4.0);
            assert_eq!(t.lower_face(at), 0.0);
        }
        assert_eq!(t.kind(), Kind::Tissue);
        assert_eq!(t.surface(), Surface::FLAT);
        assert_eq!(t.renderer(), None);
        assert!(t.as_any().downcast_ref::<Tissue>().is_some());
    }
}
