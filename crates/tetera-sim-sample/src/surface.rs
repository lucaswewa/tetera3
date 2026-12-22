//! The section's surface: where its lower face lies, as a height above the slide's own plane
//! at a pivot. A plane tilted about the pivot, and a gentle bow, a Gaussian bump many
//! millimetres wide, as a coverslip's pressure or a slide's warp gives. The height is 0 at
//! the pivot, bow and all, so that whatever is in focus there stays so. Ported from Tetera's
//! simulator.
//!
//! Positions are µm on the slide; heights µm. Every specimen lies on one, flat unless its
//! configuration says otherwise.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::{Error, Result};

/// The section's lower face.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Surface {
    /// Its slope in x and in y, µm per mm.
    pub tilt: [f64; 2],
    /// The point it tilts about, µm, where its height is 0.
    pub pivot: (f64, f64),
    /// The bow's height, µm: up if more than 0.
    pub bow: f64,
    /// The bow's width, its Gaussian's σ, mm.
    pub bow_width: f64,
    /// The bow's centre, µm.
    pub bow_centre: (f64, f64),
}

impl Default for Surface {
    fn default() -> Self {
        Self::FLAT
    }
}

impl Surface {
    /// Flat: the section's lower face on the slide's plane everywhere.
    pub const FLAT: Surface = Surface {
        tilt: [0.0, 0.0],
        pivot: (0.0, 0.0),
        bow: 0.0,
        bow_width: 10.0,
        bow_centre: (0.0, 0.0),
    };

    /// The steepest tilt taken, µm per mm, each way.
    pub const MOST_TILT: f64 = 20.0;
    /// The highest bow taken, µm, up or down.
    pub const MOST_BOW: f64 = 20.0;
    /// The bow's width taken, mm.
    pub const BOW_WIDTHS: std::ops::RangeInclusive<f64> = 1.0..=100.0;

    /// Whether it is one the simulator takes: a tilt within 20 µm a millimetre each way, a
    /// bow within 20 µm, from 1 to 100 mm wide, and every place a number.
    pub fn check(&self) -> Result<()> {
        let fine = self.tilt.iter().all(|t| t.abs() <= Self::MOST_TILT)
            && self.bow.abs() <= Self::MOST_BOW
            && Self::BOW_WIDTHS.contains(&self.bow_width)
            && [
                self.pivot.0,
                self.pivot.1,
                self.bow_centre.0,
                self.bow_centre.1,
            ]
            .iter()
            .all(|v| v.is_finite());
        if !fine {
            return Err(Error::invalid_argument(format!(
                "a surface tilted {:?} µm/mm about {:?}, bowed {} µm over {} mm at {:?}: a tilt within {} µm/mm each way, a bow within {} µm, from {} to {} mm wide, and places that are numbers",
                self.tilt,
                self.pivot,
                self.bow,
                self.bow_width,
                self.bow_centre,
                Self::MOST_TILT,
                Self::MOST_BOW,
                Self::BOW_WIDTHS.start(),
                Self::BOW_WIDTHS.end(),
            )));
        }
        Ok(())
    }

    /// Whether it is flat: no tilt and no bow.
    pub fn is_flat(&self) -> bool {
        self.tilt == [0.0, 0.0] && self.bow == 0.0
    }

    /// The bow's Gaussian at (`x`, `y`), 1 at its centre.
    pub(crate) fn bump(&self, x: f64, y: f64) -> f64 {
        let w = self.bow_width * 1_000.0;
        let (dx, dy) = (x - self.bow_centre.0, y - self.bow_centre.1);
        (-(dx * dx + dy * dy) / (2.0 * w * w)).exp()
    }

    /// The tilted plane's height at (`x`, `y`).
    fn plane(&self, x: f64, y: f64) -> f64 {
        (self.tilt[0] * (x - self.pivot.0) + self.tilt[1] * (y - self.pivot.1)) / 1_000.0
    }

    /// Its height at (`x`, `y`), µm: 0 at the pivot.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        if self.is_flat() {
            return 0.0;
        }
        self.plane(x, y) + self.bow * (self.bump(x, y) - self.bump(self.pivot.0, self.pivot.1))
    }

    /// Its least and greatest heights over the box (`x0`, `y0`) to (`x1`, `y1`), or bounds
    /// on them: never narrower than the heights, so that every point of the box lies between
    /// them. The plane's are at the box's corners; the bump's greatest at the box's point
    /// nearest its centre, and its least at the corner farthest from it.
    pub fn range(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> (f64, f64) {
        if self.is_flat() {
            return (0.0, 0.0);
        }
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
        let planes = corners.map(|(x, y)| self.plane(x, y));
        let low = planes.iter().copied().fold(f64::INFINITY, f64::min);
        let high = planes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let (cx, cy) = self.bow_centre;
        let nearest = self.bump(cx.clamp(x0, x1), cy.clamp(y0, y1));
        let farthest = corners
            .map(|(x, y)| self.bump(x, y))
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let (least, most) = if self.bow >= 0.0 {
            (self.bow * farthest, self.bow * nearest)
        } else {
            (self.bow * nearest, self.bow * farthest)
        };
        let at_pivot = self.bow * self.bump(self.pivot.0, self.pivot.1);
        (low + least - at_pivot, high + most - at_pivot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tilted() -> Surface {
        Surface {
            tilt: [0.5, -1.0],
            pivot: (2_000.0, 1_000.0),
            bow: 0.0,
            ..Surface::FLAT
        }
    }

    fn bowed() -> Surface {
        Surface {
            tilt: [0.3, 0.2],
            pivot: (2_000.0, 2_000.0),
            bow: 2.0,
            bow_width: 10.0,
            bow_centre: (7_000.0, 6_000.0),
        }
    }

    #[test]
    fn its_height_is_the_tilt_about_the_pivot_and_the_bow_and_0_at_the_pivot() {
        assert_eq!(Surface::FLAT.height(5_000.0, -3_000.0), 0.0);
        assert!(Surface::FLAT.is_flat() && !tilted().is_flat() && !bowed().is_flat());
        let t = tilted();
        assert_eq!(t.height(2_000.0, 1_000.0), 0.0);
        // 2 mm up x at 0.5 µm/mm, and 1 mm down y at −1 µm/mm.
        assert!((t.height(4_000.0, 0.0) - 2.0).abs() < 1e-12);
        assert!((t.height(2_000.0, 3_000.0) + 2.0).abs() < 1e-12);
        let b = bowed();
        assert!(
            b.height(2_000.0, 2_000.0).abs() < 1e-12,
            "0 at the pivot, bow and all"
        );
        // At the bow's centre: the plane's 0.3 · 5 + 0.2 · 4, and the bow, less its share at
        // the pivot, 41 mm² from its centre.
        let expected = 1.5 + 0.8 + 2.0 * (1.0 - (-41.0f64 / 200.0).exp());
        assert!((b.height(7_000.0, 6_000.0) - expected).abs() < 1e-9);
        // The bow falls away as a Gaussian 10 mm wide: one σ out, e^−½ of its height.
        let one_out = b.height(17_000.0, 6_000.0) - b.plane(17_000.0, 6_000.0);
        let at_pivot = 2.0 * (-41.0f64 / 200.0).exp();
        assert!((one_out - (2.0 * (-0.5f64).exp() - at_pivot)).abs() < 1e-9);
        let down = Surface { bow: -2.0, ..b };
        assert!((down.height(7_000.0, 6_000.0) - (2.3 - (expected - 2.3))).abs() < 1e-9);
    }

    #[test]
    fn its_range_over_a_box_holds_every_height_in_it_and_is_close() {
        let boxes = [
            (6_000.0, 5_000.0, 8_000.0, 7_000.0),
            (6_900.0, 5_900.0, 7_600.0, 6_400.0),
            (12_000.0, 1_000.0, 13_300.0, 1_900.0),
            (-5_000.0, -5_000.0, 30_000.0, 30_000.0),
        ];
        for s in [
            tilted(),
            bowed(),
            Surface {
                bow: -3.0,
                ..bowed()
            },
            Surface {
                tilt: [0.0, 0.0],
                ..bowed()
            },
        ] {
            for (x0, y0, x1, y1) in boxes {
                let (low, high) = s.range(x0, y0, x1, y1);
                let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
                for i in 0..=60 {
                    for j in 0..=60 {
                        let x = x0 + (x1 - x0) * f64::from(i) / 60.0;
                        let y = y0 + (y1 - y0) * f64::from(j) / 60.0;
                        let h = s.height(x, y);
                        assert!(
                            low - 1e-9 <= h && h <= high + 1e-9,
                            "{s:?} at ({x}, {y}): {h} not within {low} to {high}"
                        );
                        least = least.min(h);
                        most = most.max(h);
                    }
                }
                // No wider than the bow's whole height beyond the heights found.
                assert!(
                    least - low <= s.bow.abs() + 1e-9 && high - most <= s.bow.abs() + 1e-9,
                    "{s:?} over {:?}: {low} to {high} against {least} to {most}",
                    (x0, y0, x1, y1)
                );
                if s.bow == 0.0 {
                    assert!((least - low).abs() < 1e-9 && (high - most).abs() < 1e-9);
                }
            }
        }
        // A bow alone, up or down, is exact: at a box's point nearest its centre, and at the
        // corner farthest from it, both on the grid here.
        for bow in [2.0, -3.0] {
            let alone = Surface {
                tilt: [0.0, 0.0],
                bow,
                ..bowed()
            };
            for (x0, y0, x1, y1) in [boxes[0], boxes[2]] {
                let (low, high) = alone.range(x0, y0, x1, y1);
                let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
                let (cx, cy) = alone.bow_centre;
                let nearest = alone.height(cx.clamp(x0, x1), cy.clamp(y0, y1));
                let heights = corners.map(|(x, y)| alone.height(x, y));
                let farthest = if bow > 0.0 {
                    heights.iter().copied().fold(f64::INFINITY, f64::min)
                } else {
                    heights.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                };
                let (least, most) = if bow > 0.0 {
                    (farthest, nearest)
                } else {
                    (nearest, farthest)
                };
                assert!(
                    (low - least).abs() < 1e-9 && (high - most).abs() < 1e-9,
                    "bowed {bow} over {:?}: {low} to {high} against {least} to {most}",
                    (x0, y0, x1, y1)
                );
            }
        }
        assert_eq!(Surface::FLAT.range(0.0, 0.0, 1e5, 1e5), (0.0, 0.0));
    }

    #[test]
    fn a_surface_too_steep_too_bowed_or_not_a_number_is_refused() {
        assert!(Surface::FLAT.check().is_ok() && bowed().check().is_ok());
        let edge = Surface {
            tilt: [20.0, -20.0],
            bow: -20.0,
            bow_width: 100.0,
            ..bowed()
        };
        assert!(edge.check().is_ok());
        assert!(
            Surface {
                bow_width: 1.0,
                ..bowed()
            }
            .check()
            .is_ok()
        );
        for wrong in [
            Surface {
                tilt: [20.01, 0.0],
                ..bowed()
            },
            Surface {
                tilt: [0.0, -20.01],
                ..bowed()
            },
            Surface {
                tilt: [f64::NAN, 0.0],
                ..bowed()
            },
            Surface {
                bow: 20.01,
                ..bowed()
            },
            Surface {
                bow: -20.01,
                ..bowed()
            },
            Surface {
                bow: f64::NAN,
                ..bowed()
            },
            Surface {
                bow_width: 0.99,
                ..bowed()
            },
            Surface {
                bow_width: 100.01,
                ..bowed()
            },
            Surface {
                bow_width: f64::NAN,
                ..bowed()
            },
            Surface {
                pivot: (f64::INFINITY, 0.0),
                ..bowed()
            },
            Surface {
                pivot: (0.0, f64::NAN),
                ..bowed()
            },
            Surface {
                bow_centre: (f64::NAN, 0.0),
                ..bowed()
            },
            Surface {
                bow_centre: (0.0, f64::NEG_INFINITY),
                ..bowed()
            },
        ] {
            let e = wrong.check().unwrap_err();
            assert!(e.message().contains("within 20 µm/mm"), "{wrong:?}: {e}");
        }
    }
}
