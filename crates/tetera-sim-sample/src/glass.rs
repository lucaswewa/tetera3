//! Clear glass and nothing on it: what a slide is with no specimen, and the light a camera
//! sees through it.

use crate::specimen::{Area, Kind, Nucleus, Patch, Specimen, Transmittance, View};
use crate::surface::Surface;
use crate::tiles::CacheStats;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::Any;
use tetera_core::{PointUm, Result};

/// What a [`Glass`] is: only the surface it lies on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GlassConfig {
    /// The surface of the slide.
    pub surface: Surface,
}

/// Clear glass: it lets all the light through, everywhere, and holds nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Glass {
    surface: Surface,
}

impl Glass {
    /// The glass `config` describes.
    pub fn new(config: GlassConfig) -> Result<Self> {
        config.surface.check()?;
        Ok(Self {
            surface: config.surface,
        })
    }
}

impl Specimen for Glass {
    fn kind(&self) -> Kind {
        Kind::Glass
    }

    fn render(&self, view: &View) -> Result<Transmittance> {
        view.check()?;
        Ok(Transmittance::clear(view.width, view.height))
    }

    fn draw(&self, patch: &Patch) -> Result<Transmittance> {
        patch.check()?;
        Ok(Transmittance::clear(patch.size.0, patch.size.1))
    }

    fn nuclei(&self, area: &Area) -> Result<Vec<Nucleus>> {
        area.check()?;
        Ok(Vec::new())
    }

    fn tissue(&self, _: PointUm) -> f32 {
        0.0
    }

    fn surface(&self) -> Surface {
        self.surface
    }

    fn thickness(&self, _: PointUm) -> f32 {
        0.0
    }

    fn cache(&self) -> CacheStats {
        CacheStats::default()
    }

    fn renderer(&self) -> Option<&str> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specimen::Depth;

    #[test]
    fn glass_lets_all_the_light_through_and_holds_nothing() {
        let glass = Glass::new(GlassConfig::default()).unwrap();
        let view = View::new(PointUm::new(-5.0, 3.0), 7, 4, 0.3);
        assert_eq!(glass.render(&view).unwrap(), Transmittance::clear(7, 4));
        let patch = Patch {
            level: 2,
            first: (-9, 9),
            size: (3, 5),
            depth: Depth::Layers { first: 0, count: 1 },
        };
        assert_eq!(glass.draw(&patch).unwrap(), Transmittance::clear(3, 5));
        let area = Area::new(PointUm::new(0.0, 0.0), PointUm::new(100.0, 100.0));
        assert!(glass.nuclei(&area).unwrap().is_empty());
        assert_eq!(glass.tissue(PointUm::new(1.0, 1.0)), 0.0);
        assert_eq!(glass.thickness(PointUm::new(1.0, 1.0)), 0.0);
        assert_eq!(glass.cache(), CacheStats::default());
        assert_eq!((glass.kind(), glass.renderer()), (Kind::Glass, None));
        assert!(glass.render(&View { width: 0, ..view }).is_err());
        assert!(
            glass
                .draw(&Patch {
                    size: (0, 1),
                    ..patch
                })
                .is_err()
        );
    }

    #[test]
    fn glass_lies_on_its_surface() {
        let surface = Surface {
            tilt: [5.0, 0.0],
            ..Surface::FLAT
        };
        let glass = Glass::new(GlassConfig { surface }).unwrap();
        assert_eq!(glass.surface(), surface);
        assert_eq!(
            glass.lower_face(PointUm::new(1_000.0, 0.0)),
            surface.height(1_000.0, 0.0)
        );
        let bad = Surface {
            tilt: [f64::NAN, 0.0],
            ..Surface::FLAT
        };
        assert!(Glass::new(GlassConfig { surface: bad }).is_err());
    }
}
