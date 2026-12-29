//! A mapping's arithmetic for the camera as it is set now (ADR-0041, 4, 5 and 15).

use super::{CameraStageMapping, Geometry};
use crate::Setup;
use tetera_core::geometry::{Micrometres, Pixels};
use tetera_core::{Affine2, PointPx, PointUm, Rect, VectorPx, VectorUm};

/// A record of the mapping, scaled to the camera as it is set now: what a point or a
/// displacement of the frames now is on the stage, and back. Made by [`Mapping::new`], or
/// [`current`](super::current) from the settings store.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    record: CameraStageMapping,
    now: Setup,
    /// The matrix for the frames now.
    to_stage: Affine2<Pixels, Micrometres>,
    to_image: Affine2<Micrometres, Pixels>,
    /// The middle of the frames measured, as they lie on the sensor now, in the pixels now.
    anchor: PointPx,
}

impl Mapping {
    /// `record`'s mapping for the camera set up as `now`: none where the record is stale there
    /// ([`CameraStageMapping::is_stale`]), or isn't a mapping one can use: its matrix with no
    /// inverse, or its step not a length.
    pub fn new(record: CameraStageMapping, now: &Setup) -> Option<Mapping> {
        if record.is_stale(now) || !(record.step_um.is_finite() && record.step_um > 0.0) {
            return None;
        }
        let then = &record.setup;
        let (btx, bty) = (f64::from(then.binning.x), f64::from(then.binning.y));
        let (bnx, bny) = (f64::from(now.binning.x), f64::from(now.binning.y));
        // A pixel now is `now / then` of the pixels measured, along each axis.
        let (rx, ry) = (bnx / btx, bny / bty);
        let [[a, b], [c, d]] = record.image_to_stage;
        let to_stage = Affine2::new(a * rx, b * ry, 0.0, c * rx, d * ry, 0.0);
        let to_image = to_stage.inverse()?;
        let finite = [to_image.xx, to_image.xy, to_image.yx, to_image.yy];
        if !finite.iter().all(|v| v.is_finite()) {
            return None;
        }
        let (tx, ty) = corner(then.roi);
        let (nx, ny) = corner(now.roi);
        let anchor = PointPx::new(
            (tx - nx + f64::from(then.width) / 2.0 * btx) / bnx,
            (ty - ny + f64::from(then.height) / 2.0 * bty) / bny,
        );
        Some(Mapping {
            record,
            now: now.clone(),
            to_stage,
            to_image,
            anchor,
        })
    }

    /// The record it was made from.
    pub fn record(&self) -> &CameraStageMapping {
        &self.record
    }

    /// The setup it holds for: the camera as it is set now.
    pub fn setup(&self) -> &Setup {
        &self.now
    }

    /// The matrix for the frames now, by rows, as the record's is for the frames it measured:
    /// the stage's move, µm, that moves the content a pixel right, its first column, and a
    /// pixel down, its second.
    pub fn image_to_stage_matrix(&self) -> [[f64; 2]; 2] {
        let m = &self.to_stage;
        [[m.xx, m.xy], [m.yx, m.yy]]
    }

    /// The stage's move, µm, that moves the image's content by `d`, pixels of the frames now.
    pub fn image_to_stage(&self, d: VectorPx) -> VectorUm {
        self.to_stage.apply_vector(d)
    }

    /// How far the image's content moves, pixels of the frames now, when the stage moves by
    /// `v`, µm.
    pub fn stage_to_image(&self, v: VectorUm) -> VectorPx {
        self.to_image.apply_vector(v)
    }

    /// The middle of the frames now: half their width across, and half their height down.
    pub fn middle(&self) -> PointPx {
        PointPx::new(
            f64::from(self.now.width) / 2.0,
            f64::from(self.now.height) / 2.0,
        )
    }

    /// The stage's move, µm, that brings what the frames now show at `p` to their middle: the
    /// double-click's (P3.10).
    pub fn to_middle(&self, p: PointPx) -> VectorUm {
        self.image_to_stage(self.middle() - p)
    }

    /// Where on the stage what a frame now shows at `p` lies, the frame taken with the stage at
    /// `stage`: where the stage stands with it at the middle of the frames measured, as they
    /// lie on the sensor now, which is the frames' middle now unless the region or binning has
    /// moved it.
    pub fn stage_at(&self, p: PointPx, stage: PointUm) -> PointUm {
        stage + self.image_to_stage(self.anchor - p)
    }

    /// Where a frame now, taken with the stage at `stage`, shows what lies at `q` on the stage:
    /// [`Mapping::stage_at`]'s inverse.
    pub fn image_at(&self, q: PointUm, stage: PointUm) -> PointPx {
        self.anchor - self.stage_to_image(q - stage)
    }

    /// The field of view of the frames now.
    pub fn field_of_view(&self) -> FieldOfView {
        FieldOfView {
            across: self.image_to_stage(VectorPx::new(f64::from(self.now.width), 0.0)),
            down: self.image_to_stage(VectorPx::new(0.0, f64::from(self.now.height))),
            step_um: self.record.step_um,
        }
    }

    /// What the matrix for the frames now says of the camera against the stage.
    pub fn geometry(&self) -> Geometry {
        Geometry::of(&self.image_to_stage_matrix())
    }
}

/// A region's top left corner, in the mode's pixels: the mode's own where it is the whole.
fn corner(roi: Option<Rect>) -> (f64, f64) {
    roi.map_or((0.0, 0.0), |r| (f64::from(r.x), f64::from(r.y)))
}

/// The field of view: the stage's moves that move the image's content by the frames' width
/// and by their height, in µm, and in the stage's steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldOfView {
    /// The stage's move that moves the content right by the frames' width, µm.
    pub across: VectorUm,
    /// The stage's move that moves the content down by the frames' height, µm.
    pub down: VectorUm,
    /// The stage's step, µm, as the mapping was measured with it.
    pub step_um: f64,
}

impl FieldOfView {
    /// Its width on the stage, µm.
    pub fn width_um(&self) -> f64 {
        self.across.length()
    }

    /// Its height on the stage, µm.
    pub fn height_um(&self) -> f64 {
        self.down.length()
    }

    /// Its width on the stage, in the stage's steps.
    pub fn width_steps(&self) -> f64 {
        self.width_um() / self.step_um
    }

    /// Its height on the stage, in the stage's steps.
    pub fn height_steps(&self) -> f64 {
        self.height_um() / self.step_um
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::tests::{record, setup};
    use tetera_core::frame::{Binning, PixelFormat};

    const WITHIN: f64 = 1e-9;

    fn near_px(a: PointPx, b: PointPx) -> bool {
        a.distance(b) < WITHIN
    }

    fn near_um(a: VectorUm, b: VectorUm) -> bool {
        (a - b).length() < WITHIN
    }

    /// The record's mapping for `now`.
    fn mapping(now: &Setup) -> Mapping {
        Mapping::new(record(), now).expect("it holds")
    }

    /// Points across the frame, and beyond it.
    const POINTS: [(f64, f64); 6] = [
        (0.0, 0.0),
        (800.0, 600.0),
        (1599.5, 0.5),
        (123.25, 987.75),
        (-400.0, 1300.0),
        (2000.0, -50.0),
    ];

    #[test]
    fn a_point_comes_to_the_middle_by_the_matrix_times_the_way_there() {
        let mapping = mapping(&setup());
        let middle = mapping.middle();
        assert_eq!(middle, PointPx::new(800.0, 600.0));
        for (x, y) in POINTS {
            let p = PointPx::new(x, y);
            let moved = mapping.to_middle(p);
            assert!(near_px(p + mapping.stage_to_image(moved), middle), "{p:?}");
            let [[a, b], [c, d]] = record().image_to_stage;
            let (dx, dy) = (middle.x - x, middle.y - y);
            assert!(near_um(
                moved,
                VectorUm::new(a * dx + b * dy, c * dx + d * dy)
            ));
        }
        assert!(near_um(mapping.to_middle(middle), VectorUm::ZERO));
    }

    #[test]
    fn a_displacement_goes_there_and_back() {
        let mapping = mapping(&setup());
        for (x, y) in POINTS {
            let d = VectorPx::new(x, y);
            let back = mapping.stage_to_image(mapping.image_to_stage(d));
            assert!((back - d).length() < WITHIN, "{d:?}");
        }
    }

    #[test]
    fn a_point_lies_on_the_stage_where_bringing_it_to_the_middle_would_put_the_stage() {
        let mapping = mapping(&setup());
        let stage = PointUm::new(1_250.0, -730.5);
        assert!((mapping.stage_at(mapping.middle(), stage)).distance(stage) < WITHIN);
        for (x, y) in POINTS {
            let p = PointPx::new(x, y);
            let on_stage = mapping.stage_at(p, stage);
            assert!(
                on_stage.distance(stage + mapping.to_middle(p)) < WITHIN,
                "{p:?}"
            );
            assert!(near_px(mapping.image_at(on_stage, stage), p), "{p:?}");
        }
    }

    #[test]
    fn binned_the_same_point_of_the_field_moves_the_same_way() {
        let now = Setup {
            binning: Binning::new(2, 4).unwrap(),
            width: 800,
            height: 300,
            ..setup()
        };
        let (then, now) = (mapping(&setup()), mapping(&now));
        for (x, y) in POINTS {
            // The same point of the field, in each one's pixels.
            let p = PointPx::new(x, y);
            let q = PointPx::new(x / 2.0, y / 4.0);
            assert!(near_um(now.to_middle(q), then.to_middle(p)), "{p:?}");
            let stage = PointUm::new(10.0, 20.0);
            assert!(now.stage_at(q, stage).distance(then.stage_at(p, stage)) < WITHIN);
        }
        let [[a, b], [c, d]] = record().image_to_stage;
        assert_eq!(
            now.image_to_stage_matrix(),
            [[a * 2.0, b * 4.0], [c * 2.0, d * 4.0]]
        );
        // A pixel twice as wide is twice the size across, and four times down.
        let geometry = now.geometry();
        assert!(
            (geometry.anisotropy - (2.0 - 4.0) / 3.0).abs() < WITHIN,
            "{geometry:?}"
        );
    }

    #[test]
    fn a_region_moves_the_middle_but_not_what_a_point_shows() {
        let full = mapping(&setup());
        // The top left quarter, then a region of the middle, binned 2 × 2.
        let regions = [
            (Rect::new(0, 0, 800, 600), Binning::NONE, 800, 600),
            (
                Rect::new(400, 300, 800, 600),
                Binning::new(2, 2).unwrap(),
                400,
                300,
            ),
        ];
        for (roi, binning, width, height) in regions {
            let now = Setup {
                roi: Some(roi),
                binning,
                width,
                height,
                ..setup()
            };
            let cut = mapping(&now);
            let b = f64::from(binning.x);
            let stage = PointUm::new(-5.0, 7.5);
            for (x, y) in POINTS {
                // A point of the region, and the same in the whole frame.
                let p = PointPx::new(x, y);
                let whole = PointPx::new(f64::from(roi.x) + x * b, f64::from(roi.y) + y * b);
                let at = cut.stage_at(p, stage);
                assert!(
                    at.distance(full.stage_at(whole, stage)) < WITHIN,
                    "{roi:?} {p:?}"
                );
                assert!(near_px(cut.image_at(at, stage), p), "{roi:?} {p:?}");
            }
            // The region's own middle is what a double-click there brings things to.
            let middle = cut.middle();
            assert_eq!(
                middle,
                PointPx::new(f64::from(width) / 2.0, f64::from(height) / 2.0)
            );
            assert!(near_um(cut.to_middle(middle), VectorUm::ZERO));
        }
    }

    #[test]
    fn the_field_of_view_is_the_frames_width_and_height_on_the_stage() {
        let mapping = mapping(&setup());
        let fov = mapping.field_of_view();
        // 0.24 µm a pixel, turned: 1600 and 1200 pixels across and down.
        assert!((fov.width_um() - 384.0).abs() < WITHIN, "{fov:?}");
        assert!((fov.height_um() - 288.0).abs() < WITHIN, "{fov:?}");
        assert!(
            (fov.width_steps() - 384.0 / 0.3125).abs() < WITHIN,
            "{fov:?}"
        );
        assert!(
            (fov.height_steps() - 288.0 / 0.3125).abs() < WITHIN,
            "{fov:?}"
        );
        let moved = mapping.stage_to_image(fov.across);
        assert!((moved - VectorPx::new(1600.0, 0.0)).length() < WITHIN);
    }

    #[test]
    fn a_record_that_cant_be_used_gives_no_mapping() {
        let now = setup();
        let flat = CameraStageMapping {
            image_to_stage: [[0.24, 0.48], [0.5, 1.0]],
            ..record()
        };
        assert_eq!(Mapping::new(flat, &now), None, "a matrix with no inverse");
        let broken = CameraStageMapping {
            image_to_stage: [[f64::NAN, 0.0], [0.0, -0.24]],
            ..record()
        };
        assert_eq!(Mapping::new(broken, &now), None, "a matrix that isn't one");
        for step_um in [0.0, -1.0, f64::INFINITY] {
            let record = CameraStageMapping {
                step_um,
                ..record()
            };
            assert_eq!(Mapping::new(record, &now), None, "a step of {step_um}");
        }
        let deeper = Setup {
            format: PixelFormat::Mono16 {
                significant_bits: 12,
            },
            ..now
        };
        assert_eq!(Mapping::new(record(), &deeper), None, "another format");
    }
}
