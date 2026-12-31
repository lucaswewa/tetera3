//! A scan as the store keeps it (P4.00, ADR-0049 decision 1): its frames at their sites, one
//! tile a site, the middle of a site's stack; its frames' shape; the camera–stage mapping it
//! was taken with; and the calibration set it names. Read through `DatasetReader`'s methods
//! at 1.0 alone.

use crate::develop::{Development, Packed};
use crate::placement::{self, Frame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{Affine2, Error, FrameMeta, Id, PointUm, Result};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Dataset, DatasetReader, FrameEntry, FrameShape};
use tetera_imaging::Image;

/// How many frames' entries are read at a time.
const PAGE: usize = 256;

/// The calibration set a scan names in its metadata, `"calibration": {"set": <number>,
/// "version": <number>}` (P4.00): the set's number, and the version its frames were taken
/// under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Named {
    /// The set's number.
    pub set: u32,
    /// Its version, as the scan began.
    pub version: u32,
}

impl Named {
    /// The set `metadata`, a scan's, names: none if it names none. Refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), if what it names
    /// isn't a set's number and a version's.
    pub fn in_metadata(metadata: &serde_json::Value) -> Result<Option<Named>> {
        match metadata.get("calibration") {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(named) => serde_json::from_value(named.clone())
                .map(Some)
                .map_err(|e| {
                    Error::invalid_argument(format!(
                        "the scan's metadata names its calibration set as {named}, not a set and a \
                     version: {e}"
                    ))
                }),
        }
    }
}

/// One tile of a scan: a site's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// Its frame's number in the scan.
    pub frame: u64,
    /// Its site.
    pub site: Site,
    /// Where the stage was, µm, as the frame's record has it: across and down.
    pub stage: PointUm,
    /// Its frame's own metadata, as its camera gave it: its exposure and gain among it.
    pub meta: FrameMeta,
    /// The planes of its site's stack, of which it is the middle: 1 where the site isn't one.
    pub planes: usize,
}

/// A scan's tiles, and what places and develops them.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    /// The scan's dataset.
    pub dataset: Id<Dataset>,
    /// Its frames' shape.
    pub shape: FrameShape,
    /// The camera–stage mapping its frames were taken with: P3.02's matrix, the stage's move
    /// that moves the image's content by a pixel (ADR-0041, decision 1).
    pub camera_to_stage: Affine2<Pixels, Micrometres>,
    /// The calibration set it names, if it names one.
    pub calibration: Option<Named>,
    /// Its tiles, one a site, in the order of their sites.
    pub tiles: Vec<Tile>,
}

impl Scan {
    /// The scan `reader` reads: refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), without its frames'
    /// shape or its camera–stage mapping, if no frame is at a site, if a frame at a site has
    /// no stage position, or if it names its calibration set wrongly.
    pub fn read(reader: &dyn DatasetReader) -> Result<Scan> {
        let dataset = reader.dataset().id;
        let spec = reader.spec();
        let shape = spec.shape.ok_or_else(|| {
            Error::invalid_argument(format!("dataset {dataset} has no frames' shape to stitch"))
        })?;
        let camera_to_stage = spec.camera_to_stage.ok_or_else(|| {
            Error::invalid_argument(format!(
                "dataset {dataset} was taken without a camera–stage mapping, so its tiles \
                 can't be placed: map the camera to the stage first"
            ))
        })?;
        let calibration = Named::in_metadata(&spec.metadata)?;
        let mut sites: BTreeMap<u32, Vec<FrameEntry>> = BTreeMap::new();
        let mut from = 0;
        loop {
            let page = reader.frames(from, PAGE)?;
            let Some(last) = page.last() else { break };
            from = last.index + 1;
            for entry in page {
                if let Some(site) = entry.record.place.site {
                    sites.entry(site.index).or_default().push(entry);
                }
            }
        }
        let mut tiles = Vec::with_capacity(sites.len());
        for (_, mut stack) in sites {
            let planes = stack.len();
            stack.sort_by(|a, b| {
                let height = |e: &FrameEntry| e.record.place.plane.map(|p| (p.offset.0, p.index));
                (height(a).partial_cmp(&height(b)))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.index.cmp(&b.index))
            });
            let entry = stack.swap_remove(planes / 2);
            let site = entry.record.place.site.expect("grouped by its site");
            let stage = entry.record.stage.ok_or_else(|| {
                Error::invalid_argument(format!(
                    "frame {} of dataset {dataset}, at site {}, has no stage position, so it \
                     can't be placed",
                    entry.index, site.index
                ))
            })?;
            tiles.push(Tile {
                frame: entry.index,
                site,
                stage: PointUm::new(stage.x.0, stage.y.0),
                meta: entry.meta,
                planes,
            });
        }
        if tiles.is_empty() {
            return Err(Error::invalid_argument(format!(
                "dataset {dataset} has no frames at sites to stitch"
            )));
        }
        Ok(Scan {
            dataset,
            shape,
            camera_to_stage,
            calibration,
            tiles,
        })
    }

    /// Where the stage puts each tile, in the mosaic's pixels, and its size
    /// ([`placement::expected`]).
    pub fn frames(&self) -> Result<Vec<Frame>> {
        let size = (self.shape.width, self.shape.height);
        (self.tiles.iter())
            .map(|tile| {
                let expected = placement::expected(&self.camera_to_stage, tile.stage)?;
                Ok(Frame { expected, size })
            })
            .collect()
    }

    /// Tile `k`'s frame, read through `reader`, developed by `development`.
    pub fn develop(
        &self,
        reader: &dyn DatasetReader,
        development: &Development,
        k: usize,
    ) -> Result<Image<u8>> {
        let tile = self.tiles.get(k).ok_or_else(|| {
            Error::internal(format!("tile {k} of a scan of {}", self.tiles.len()))
        })?;
        let pixels = Packed::new(&self.shape, reader.pixels(tile.frame)?)?;
        development.develop(&pixels, &tile.meta)
    }
}
