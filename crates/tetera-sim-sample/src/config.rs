//! Which specimen lies on the slide, as a configuration names it: what a simulation chooses
//! and keeps (P1.25), and builds into one a camera draws (P1.13).

use crate::blobs::{BlobConfig, Blobs};
use crate::glass::{Glass, GlassConfig};
use crate::slide::{SlideConfig, SlideImage};
use crate::specimen::{Kind, Specimen};
use crate::targets::{Target, TargetConfig, TargetKind};
use crate::tiles::Options;
use crate::tissue::{Tissue, TissueConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tetera_core::Result;

/// A specimen, by its kind and what it is: `{"kind": "blobs", "density": 800}`. Each field
/// left out takes its default, but an image's path and pixel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpecimenConfig {
    /// A section of stained tissue: [`Tissue`].
    Tissue(TissueConfig),
    /// Sparse blobs on clear glass: [`Blobs`].
    Blobs(BlobConfig),
    /// A picture laid on the slide: [`SlideImage`].
    Image(SlideConfig),
    /// Clear glass: [`Glass`].
    Glass(GlassConfig),
    /// A stage micrometer, a calibration target: [`Target`] (P3.08).
    Micrometer(TargetConfig),
    /// A colour chart, a calibration target: [`Target`] (P3.08).
    ColourChart(TargetConfig),
}

impl Default for SpecimenConfig {
    /// Blobs, like OpenFlexure's default specimen.
    fn default() -> Self {
        SpecimenConfig::Blobs(BlobConfig::default())
    }
}

impl SpecimenConfig {
    /// Its kind.
    pub fn kind(&self) -> Kind {
        match self {
            SpecimenConfig::Tissue(_) => Kind::Tissue,
            SpecimenConfig::Blobs(_) => Kind::Blobs,
            SpecimenConfig::Image(_) => Kind::Image,
            SpecimenConfig::Glass(_) => Kind::Glass,
            SpecimenConfig::Micrometer(_) => Kind::Micrometer,
            SpecimenConfig::ColourChart(_) => Kind::ColourChart,
        }
    }

    /// The specimen, with the default cache and renderer, to hold and draw from any thread.
    pub fn build(&self) -> Result<Arc<dyn Specimen>> {
        self.build_with(&Options::new())
    }

    /// The specimen, its tiles kept and drawn as `options` says.
    pub fn build_with(&self, options: &Options) -> Result<Arc<dyn Specimen>> {
        let specimen: Arc<dyn Specimen> = match self {
            SpecimenConfig::Tissue(config) => Arc::new(Tissue::with(config.clone(), options)?),
            SpecimenConfig::Blobs(config) => Arc::new(Blobs::with(config.clone(), options)?),
            SpecimenConfig::Image(config) => Arc::new(SlideImage::open_with(config, options)?),
            SpecimenConfig::Glass(config) => Arc::new(Glass::new(*config)?),
            SpecimenConfig::Micrometer(config) => {
                Arc::new(Target::with(TargetKind::Micrometer, *config, options)?)
            }
            SpecimenConfig::ColourChart(config) => {
                Arc::new(Target::with(TargetKind::ColourChart, *config, options)?)
            }
        };
        Ok(specimen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::he::{Piece, Stain};
    use crate::slide::Layout;
    use crate::surface::Surface;
    use serde_json::{Value, json};
    use tetera_core::schema;

    fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(SpecimenConfig)).unwrap()
    }

    #[test]
    fn its_default_is_blobs_like_openflexures() {
        assert_eq!(SpecimenConfig::default().kind(), Kind::Blobs);
        assert_eq!(
            serde_json::to_value(SpecimenConfig::default()).unwrap()["kind"],
            "blobs"
        );
    }

    #[test]
    fn a_configuration_names_its_kind_and_takes_defaults() {
        let read = |v: Value| serde_json::from_value::<SpecimenConfig>(v).unwrap();
        assert_eq!(
            read(json!({"kind": "blobs", "density": 800.0})),
            SpecimenConfig::Blobs(BlobConfig {
                density: 800.0,
                ..BlobConfig::default()
            })
        );
        assert_eq!(
            read(json!({"kind": "tissue"})),
            SpecimenConfig::Tissue(TissueConfig::default())
        );
        assert_eq!(
            read(json!({"kind": "glass"})),
            SpecimenConfig::Glass(GlassConfig::default())
        );
        assert_eq!(
            read(json!({"kind": "micrometer", "centre": [100.0, -50.0]})),
            SpecimenConfig::Micrometer(TargetConfig {
                centre: [100.0, -50.0],
                surface: Surface::FLAT,
            })
        );
        assert_eq!(
            read(json!({"kind": "colour_chart"})),
            SpecimenConfig::ColourChart(TargetConfig::default())
        );
        assert_eq!(
            read(json!({"kind": "image", "path": "C:\\slides\\a.png", "pixel": 0.5})),
            SpecimenConfig::Image(SlideConfig {
                path: "C:\\slides\\a.png".into(),
                pixel: 0.5,
                layout: Layout::Repeat,
                surface: Surface::FLAT,
            })
        );
        for wrong in [
            json!({"density": 800.0}),
            json!({"kind": "smear"}),
            json!({"kind": "blobs", "densty": 800.0}),
            json!({"kind": "tissue", "stain": {"eosine": 1.0}}),
            json!({"kind": "glass", "surface": {"tlit": [1.0, 0.0]}}),
            json!({"kind": "image", "pixel": 0.5}),
            json!({"kind": "micrometer", "centre": [1.0]}),
            json!({"kind": "colour_chart", "pitch": 200.0}),
        ] {
            assert!(
                serde_json::from_value::<SpecimenConfig>(wrong.clone()).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn every_configuration_goes_there_and_back() {
        let configs = [
            SpecimenConfig::default(),
            SpecimenConfig::Tissue(TissueConfig {
                seed: 99,
                folds: true,
                pieces: vec![Piece {
                    centre: [1_000.0, -500.0],
                    radii: [2_000.0, 900.0],
                }],
                stain: Stain {
                    haematoxylin: 1.5,
                    ..Stain::MODEL
                },
                surface: Surface {
                    tilt: [2.0, -1.0],
                    pivot: (10.0, 20.0),
                    ..Surface::FLAT
                },
                ..TissueConfig::default()
            }),
            SpecimenConfig::Blobs(BlobConfig {
                period: Some(250.0),
                colours: vec![[1, 2, 3]],
                ..BlobConfig::default()
            }),
            SpecimenConfig::Image(SlideConfig {
                path: "slides/a.tiff".into(),
                pixel: 0.25,
                layout: Layout::Once,
                surface: Surface::FLAT,
            }),
            SpecimenConfig::Glass(GlassConfig::default()),
            SpecimenConfig::Micrometer(TargetConfig {
                centre: [2_000.0, 3_000.0],
                surface: Surface {
                    tilt: [1.5, 0.0],
                    ..Surface::FLAT
                },
            }),
            SpecimenConfig::ColourChart(TargetConfig::default()),
        ];
        for config in configs {
            let json = serde_json::to_value(&config).unwrap();
            assert_eq!(
                serde_json::from_value::<SpecimenConfig>(json.clone()).unwrap(),
                config
            );
            let faults = schema::validate(&schema(), &json);
            assert!(faults.is_empty(), "{json}: {faults:?}");
        }
    }

    #[test]
    fn its_schema_is_one_the_core_checks() {
        let schema = schema();
        assert_eq!(schema::unsupported(&schema), Vec::new());
        for wrong in [
            json!({"kind": "smear"}),
            json!({"kind": "blobs", "density": "many"}),
            json!({"kind": "blobs", "densty": 800.0}),
            json!({"kind": "image", "pixel": 0.5}),
        ] {
            assert!(!schema::validate(&schema, &wrong).is_empty(), "{wrong}");
        }
    }

    #[test]
    fn a_configuration_builds_its_specimen_or_says_why_not() {
        let options = Options::cpu();
        for config in [
            SpecimenConfig::default(),
            SpecimenConfig::Tissue(TissueConfig::default()),
            SpecimenConfig::Glass(GlassConfig::default()),
            SpecimenConfig::Micrometer(TargetConfig::default()),
            SpecimenConfig::ColourChart(TargetConfig::default()),
        ] {
            let specimen = config.build_with(&options).unwrap();
            assert_eq!(specimen.kind(), config.kind());
            assert_eq!(specimen.renderer(), None);
        }
        let wrong = SpecimenConfig::Blobs(BlobConfig {
            colours: Vec::new(),
            ..BlobConfig::default()
        });
        assert!(wrong.build_with(&options).is_err());
        let far = SpecimenConfig::Micrometer(TargetConfig {
            centre: [f64::INFINITY, 0.0],
            ..TargetConfig::default()
        });
        assert!(far.build_with(&options).is_err());
        let missing = SpecimenConfig::Image(SlideConfig {
            path: std::env::temp_dir().join("tetera-sim-sample-no-such-slide.png"),
            pixel: 1.0,
            layout: Layout::Repeat,
            surface: Surface::FLAT,
        });
        let e = missing.build_with(&options).unwrap_err();
        assert_eq!(e.kind(), tetera_core::ErrorKind::NotFound, "{e}");
        assert!(
            SpecimenConfig::default().build().is_ok(),
            "with the GPU's renderer, if any"
        );
    }
}
