//! Projects and datasets: what a new dataset will hold, and the record of one as the store
//! lists it.
//!
//! A dataset is one run of a workflow: a capture, a burst, a z-stack, a scan, a sequence, or a
//! result derived from another dataset. It is [`DatasetState::Writing`] from the moment it is
//! begun, and listed at once, so the Gallery shows a scan as it runs. It ends
//! [`Complete`](DatasetState::Complete), or [`Incomplete`](DatasetState::Incomplete) when it
//! was abandoned, its writer dropped, or the service stopped: an incomplete dataset is kept,
//! as OpenFlexure keeps an unfinished scan.

use crate::artifact::Artifact;
use crate::name::{check_dataset_name, check_file_name};
use crate::record::FrameEntry;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::frame::FrameLayout;
use tetera_core::geometry::{Affine2, Micrometres, Pixels};
use tetera_core::{Error, Frame, Id, PixelFormat, Result, Um, UtcTime};

/// A project: a named set of datasets, which is a folder on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    /// Its ID.
    pub id: Id<Project>,
    /// Its name, unique whatever its case, as the folder's is on Windows.
    pub name: String,
    /// When it was made.
    pub created: UtcTime,
}

impl Project {
    /// Whether `name` may name a project, as [`check_file_name`] says.
    pub fn check_name(name: &str) -> Result<()> {
        check_file_name("a project", name)
    }
}

/// What a dataset is a run of. The Gallery filters by it, and its card type shows it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DatasetKind {
    /// One frame.
    Capture,
    /// Frames taken one after another, as fast as they come.
    Burst,
    /// Planes along z, at one place.
    Stack,
    /// Sites across the slide, each a frame or a stack.
    Scan,
    /// Frames over time, each a frame, a stack or a scan.
    Sequence,
    /// What processing made from another dataset, its source.
    Result,
}

impl DatasetKind {
    /// Every kind.
    pub const ALL: [Self; 6] = [
        Self::Capture,
        Self::Burst,
        Self::Stack,
        Self::Scan,
        Self::Sequence,
        Self::Result,
    ];

    /// Its name, as it serialises: `capture`, `burst`, and so on.
    pub fn name(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Burst => "burst",
            Self::Stack => "stack",
            Self::Scan => "scan",
            Self::Sequence => "sequence",
            Self::Result => "result",
        }
    }

    /// The most frames it holds: one for a capture, else no limit.
    pub fn most_frames(self) -> Option<u64> {
        (self == Self::Capture).then_some(1)
    }
}

/// Where a dataset is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DatasetState {
    /// Its writer is writing it.
    Writing,
    /// Its writer finished it.
    Complete,
    /// It was stopped before it finished: abandoned, its writer dropped, or the service
    /// stopped. What was written is kept.
    Incomplete,
}

/// The shape every frame of a dataset has: its format and size. Frames are kept packed,
/// each row straight after the one above, 16-bit words little-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct FrameShape {
    /// The pixel format: raw Bayer, grey or RGB, of 8 or 16 bits.
    pub format: PixelFormat,
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
}

impl FrameShape {
    /// The shape of `width` × `height` frames of `format`, checked as [`FrameShape::check`].
    pub fn new(format: PixelFormat, width: u32, height: u32) -> Result<Self> {
        let shape = Self {
            format,
            width,
            height,
        };
        shape.check()?;
        Ok(shape)
    }

    /// The shape of frames laid out as `layout`, without its stride.
    pub fn of(layout: &FrameLayout) -> Self {
        Self {
            format: layout.format,
            width: layout.width,
            height: layout.height,
        }
    }

    /// Whether a dataset may hold frames of this shape: raw Bayer, grey or RGB, of 8 or 16
    /// bits, as the camera gave them (plan §4.6), and not empty.
    pub fn check(&self) -> Result<()> {
        match self.format {
            PixelFormat::Bayer8 { .. }
            | PixelFormat::Bayer16 { .. }
            | PixelFormat::Mono8
            | PixelFormat::Mono16 { .. }
            | PixelFormat::Rgb8
            | PixelFormat::Rgb16 => {}
            other => {
                return Err(Error::invalid_argument(format!(
                    "a dataset holds raw Bayer, grey or RGB frames, not {other:?}"
                )));
            }
        }
        if self.width == 0 || self.height == 0 {
            return Err(Error::invalid_argument(format!(
                "a dataset's frames can't be {} × {}",
                self.width, self.height
            )));
        }
        Ok(())
    }

    /// The bytes of one packed row.
    pub fn row_bytes(&self) -> usize {
        self.width as usize * self.format.bytes_per_pixel()
    }

    /// The bytes of one packed frame.
    pub fn bytes(&self) -> usize {
        self.row_bytes() * self.height as usize
    }

    /// `frame`'s pixels, packed: refused unless its format and size are this shape's.
    pub fn pack(&self, frame: &Frame) -> Result<Vec<u8>> {
        let layout = frame.layout();
        if Self::of(layout) != *self {
            return Err(Error::invalid_argument(format!(
                "a {} × {} {:?} frame, in a dataset of {} × {} {:?}",
                layout.width, layout.height, layout.format, self.width, self.height, self.format
            )));
        }
        let row = self.row_bytes();
        let mut packed = Vec::with_capacity(self.bytes());
        for r in frame
            .data()
            .chunks(layout.stride)
            .take(self.height as usize)
        {
            packed.extend_from_slice(&r[..row]);
        }
        Ok(packed)
    }
}

/// What a new dataset will hold, as its workflow begins it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DatasetSpec {
    /// Its name, as the Gallery shows it.
    pub name: String,
    /// What it is a run of.
    pub kind: DatasetKind,
    /// Its frames' shape; `None` for a dataset of artifacts alone, such as a result that is
    /// a table.
    #[serde(default)]
    pub shape: Option<FrameShape>,
    /// The frames it is planned to hold, if that is known: a burst of 10, a scan's sites.
    /// More are refused, and its card says how many of them it holds.
    #[serde(default)]
    pub planned: Option<u64>,
    /// A pixel's side at the sample, if it is known.
    #[serde(default)]
    pub pixel_size: Option<Um>,
    /// The camera–stage mapping as it was calibrated, if it was.
    #[serde(default)]
    pub camera_to_stage: Option<Affine2<Pixels, Micrometres>>,
    /// The workflow that made it, by its ID, such as `capture` or `snake_scan`: a card type
    /// may be for one workflow's datasets alone.
    #[serde(default)]
    pub workflow: Option<String>,
    /// For a result, the dataset it was derived from.
    #[serde(default)]
    pub source: Option<Id<Dataset>>,
    /// Anything else the workflow records of the whole run, such as its settings or a scan's
    /// plan.
    #[serde(default)]
    pub metadata: serde_json::Value,
}

impl DatasetSpec {
    /// A dataset named `name`, of `kind`, with nothing else known yet.
    pub fn new(name: impl Into<String>, kind: DatasetKind) -> Self {
        Self {
            name: name.into(),
            kind,
            shape: None,
            planned: None,
            pixel_size: None,
            camera_to_stage: None,
            workflow: None,
            source: None,
            metadata: serde_json::Value::Null,
        }
    }

    /// The same, holding frames of `shape`.
    pub fn with_shape(mut self, shape: FrameShape) -> Self {
        self.shape = Some(shape);
        self
    }

    /// Whether it may begin: its name, its shape, its plan within its kind's limit, a pixel
    /// size that is one, and a source only for a result, which must have one.
    pub fn check(&self) -> Result<()> {
        check_dataset_name(&self.name)?;
        if let Some(shape) = &self.shape {
            shape.check()?;
        }
        if let (Some(planned), Some(most)) = (self.planned, self.kind.most_frames())
            && planned > most
        {
            return Err(Error::invalid_argument(format!(
                "a {} holds at most {most} frame, not {planned}",
                self.kind.name()
            )));
        }
        if let Some(Um(size)) = self.pixel_size
            && !(size.is_finite() && size > 0.0)
        {
            return Err(Error::invalid_argument(format!(
                "a pixel's side is more than 0 µm, not {size}"
            )));
        }
        match (self.kind, self.source) {
            (DatasetKind::Result, None) => Err(Error::invalid_argument(
                "a result needs the dataset it was derived from",
            )),
            (kind, Some(_)) if kind != DatasetKind::Result => Err(Error::invalid_argument(
                format!("only a result has a source, not a {}", kind.name()),
            )),
            _ => Ok(()),
        }
    }
}

/// A dataset, as the store lists it: enough for its card in the Gallery without reading it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Dataset {
    /// Its ID. IDs sort by when they were made, so the newest has the greatest.
    pub id: Id<Dataset>,
    /// Its project.
    pub project: Id<Project>,
    /// Its name.
    pub name: String,
    /// What it is a run of.
    pub kind: DatasetKind,
    /// Where it is in its life.
    pub state: DatasetState,
    /// Why it is incomplete, if it is.
    #[serde(default)]
    pub reason: Option<String>,
    /// When it was begun, by the store's clock.
    pub created: UtcTime,
    /// When it was finished or stopped, by the store's clock.
    #[serde(default)]
    pub finished: Option<UtcTime>,
    /// The frames written.
    pub frames: u64,
    /// The frames planned, if that is known.
    #[serde(default)]
    pub planned: Option<u64>,
    /// The artifacts attached.
    pub artifacts: u64,
    /// The bytes it takes in the store, compressed or not.
    pub bytes: u64,
    /// Its frames' shape, if it holds frames.
    #[serde(default)]
    pub shape: Option<FrameShape>,
    /// A pixel's side at the sample, if it is known.
    #[serde(default)]
    pub pixel_size: Option<Um>,
    /// The workflow that made it.
    #[serde(default)]
    pub workflow: Option<String>,
    /// For a result, the dataset it was derived from.
    #[serde(default)]
    pub source: Option<Id<Dataset>>,
    /// Its thumbnail, once one is attached.
    #[serde(default)]
    pub thumbnail: Option<Id<Artifact>>,
    /// Its first frame's record, once it is written: what its card shows of how it was
    /// taken.
    #[serde(default)]
    pub first: Option<FrameEntry>,
}

impl Dataset {
    /// The record of a dataset just begun as `spec` says, in `project`, at `created`.
    pub fn begun(
        id: Id<Dataset>,
        project: Id<Project>,
        spec: &DatasetSpec,
        created: UtcTime,
    ) -> Self {
        Self {
            id,
            project,
            name: spec.name.clone(),
            kind: spec.kind,
            state: DatasetState::Writing,
            reason: None,
            created,
            finished: None,
            frames: 0,
            planned: spec.planned,
            artifacts: 0,
            bytes: 0,
            shape: spec.shape,
            pixel_size: spec.pixel_size,
            workflow: spec.workflow.clone(),
            source: spec.source,
            thumbnail: None,
            first: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::frame::{BayerPattern, FramePool, HostAllocator};

    fn bayer12() -> PixelFormat {
        PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap()
    }

    #[test]
    fn a_shape_holds_raw_grey_or_rgb_frames() {
        assert!(FrameShape::new(bayer12(), 5_472, 3_648).is_ok());
        assert!(FrameShape::new(PixelFormat::Rgb8, 4, 4).is_ok());
        assert!(FrameShape::new(PixelFormat::Rgba8, 4, 4).is_err());
        assert!(FrameShape::new(PixelFormat::PlanarF32 { planes: 1 }, 4, 4).is_err());
        assert!(FrameShape::new(PixelFormat::Mono8, 0, 4).is_err());
        let shape = FrameShape::new(bayer12(), 5_472, 3_648).unwrap();
        assert_eq!((shape.row_bytes(), shape.bytes()), (10_944, 39_923_712));
    }

    #[test]
    fn packing_drops_each_rows_padding_and_refuses_another_shape() {
        let layout = FrameLayout::new(PixelFormat::Mono8, 3, 2).unwrap();
        assert_eq!(layout.stride, 64, "padded");
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        frame.data_mut()[..3].copy_from_slice(&[1, 2, 3]);
        frame.data_mut()[64..67].copy_from_slice(&[4, 5, 6]);
        let frame = frame.freeze();
        let shape = FrameShape::of(&layout);
        assert_eq!(shape.pack(&frame).unwrap(), [1, 2, 3, 4, 5, 6]);
        let other = FrameShape::new(PixelFormat::Mono8, 2, 3).unwrap();
        assert!(
            other
                .pack(&frame)
                .unwrap_err()
                .to_string()
                .contains("3 × 2")
        );
    }

    #[test]
    fn a_spec_is_checked_before_it_begins() {
        let shape = FrameShape::new(PixelFormat::Mono8, 8, 8).unwrap();
        let capture = DatasetSpec::new("Slide", DatasetKind::Capture).with_shape(shape);
        assert!(capture.check().is_ok());
        let two = DatasetSpec {
            planned: Some(2),
            ..capture.clone()
        };
        assert!(two.check().is_err(), "a capture is one frame");
        let unnamed = DatasetSpec::new(" ", DatasetKind::Burst);
        assert!(unnamed.check().is_err());
        let orphan = DatasetSpec::new("Stitched", DatasetKind::Result);
        assert!(orphan.check().is_err(), "a result needs a source");
        let sourced = DatasetSpec {
            source: Some(Id::new()),
            ..capture.clone()
        };
        assert!(sourced.check().is_err(), "only a result has a source");
        let tiny = DatasetSpec {
            pixel_size: Some(Um(-1.0)),
            ..capture
        };
        assert!(tiny.check().is_err());
    }

    #[test]
    fn kinds_and_states_serialise_by_name() {
        for kind in DatasetKind::ALL {
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, kind.name());
        }
        assert_eq!(
            serde_json::to_value(DatasetState::Incomplete).unwrap(),
            "incomplete"
        );
        let spec: DatasetSpec =
            serde_json::from_value(serde_json::json!({"name": "Burst", "kind": "burst"})).unwrap();
        assert_eq!(spec, DatasetSpec::new("Burst", DatasetKind::Burst));
    }
}
