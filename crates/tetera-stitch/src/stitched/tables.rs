//! The stitched image's tables, as CSV (Tetera's): where each tile lies in the mosaic and how
//! far that is from where the stage put it; and each pair's shift, how sure it is, and what
//! the places found made of it.
//!
//! Each is a header, then a row a line, its values split by commas; a value there is none of
//! is left empty. Pixels are the mosaic's, its top-left pixel (0, 0), to a thousandth.

use crate::mosaic::Layout;
use crate::placement::Frame;
use crate::scan::Scan;
use crate::solve::{Fate, Tie};
use std::fmt::Write;
use tetera_ext_api::core::{PointPx, PointUm, VectorPx};

/// The table of tiles' header.
pub const TILES_HEADER: &str = "tile,frame,site,stage_x_um,stage_y_um,x_px,y_px,stage_x_px,\
                                stage_y_px,from_stage_x_px,from_stage_y_px";

/// The table of pairs' header.
pub const PAIRS_HEADER: &str = "first,second,shift_x_px,shift_y_px,ratio,peak,fate,miss_px";

/// A row of the table of tiles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileRow {
    /// Its number, as the table of pairs names it.
    pub tile: usize,
    /// Its frame's number in the scan.
    pub frame: u64,
    /// Its site's number in the scan.
    pub site: u32,
    /// Where the stage was, µm, as its frame's record has it.
    pub stage: PointUm,
    /// Where its top-left pixel lies in the mosaic.
    pub at: PointPx,
    /// Where the stage put it: each tile's place from the stage alone, all moved alike so
    /// that they and the places found agree on average.
    pub by_stage: PointPx,
}

impl TileRow {
    /// How far it lies from where the stage put it, pixels.
    pub fn from_stage(&self) -> VectorPx {
        self.at - self.by_stage
    }
}

/// A row of the table of pairs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairRow {
    /// The first tile's number.
    pub first: usize,
    /// The second's.
    pub second: usize,
    /// Where the second's top-left pixel lies from the first's, as measured: none if no shift
    /// was.
    pub shift: Option<VectorPx>,
    /// How sure the shift is: the ratio of its peak to the rest (P3.01's).
    pub ratio: Option<f64>,
    /// Its peak, from 0 to 1.
    pub peak: Option<f64>,
    /// What the places found made of it: `used`, `unsure` or `missed`.
    pub fate: &'static str,
    /// How far the places found miss its shift, pixels, where it was used or missed.
    pub miss: Option<f64>,
}

/// The rows of the table of tiles: each of `scan`'s tiles, expected at `frames`, as `layout`
/// places it.
pub fn tile_rows(scan: &Scan, frames: &[Frame], layout: &Layout) -> Vec<TileRow> {
    let n = frames.len().max(1) as f64;
    let mean = |pick: &dyn Fn(usize) -> f64| (0..frames.len()).map(pick).sum::<f64>() / n;
    let moved = VectorPx::new(
        mean(&|i| layout.places[i].x) - mean(&|i| frames[i].expected.x),
        mean(&|i| layout.places[i].y) - mean(&|i| frames[i].expected.y),
    );
    (scan.tiles.iter().zip(frames))
        .enumerate()
        .map(|(i, (tile, frame))| TileRow {
            tile: i,
            frame: tile.frame,
            site: tile.site.index,
            stage: tile.stage,
            at: layout.places[i],
            by_stage: frame.expected + moved,
        })
        .collect()
}

/// The rows of the table of pairs: each of `ties`.
pub fn pair_rows(ties: &[Tie]) -> Vec<PairRow> {
    (ties.iter())
        .map(|tie| {
            let (fate, miss) = match tie.fate {
                Fate::Used { miss } => ("used", Some(miss)),
                Fate::Unsure => ("unsure", None),
                Fate::Missed { miss } => ("missed", Some(miss)),
            };
            PairRow {
                first: tie.pair.first,
                second: tie.pair.second,
                shift: tie.shift.map(|s| s.shift),
                ratio: tie.shift.map(|s| s.ratio),
                peak: tie.shift.map(|s| s.peak),
                fate,
                miss,
            }
        })
        .collect()
}

/// `value` to a thousandth, or nothing if there is none or it isn't a number.
fn number(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.3}"),
        _ => String::new(),
    }
}

/// The table of tiles, as CSV.
pub fn tiles_csv(rows: &[TileRow]) -> String {
    let mut csv = format!("{TILES_HEADER}\n");
    for row in rows {
        let off = row.from_stage();
        let cells = [
            row.tile.to_string(),
            row.frame.to_string(),
            row.site.to_string(),
            number(Some(row.stage.x)),
            number(Some(row.stage.y)),
            number(Some(row.at.x)),
            number(Some(row.at.y)),
            number(Some(row.by_stage.x)),
            number(Some(row.by_stage.y)),
            number(Some(off.x)),
            number(Some(off.y)),
        ];
        let _ = writeln!(csv, "{}", cells.join(","));
    }
    csv
}

/// The table of pairs, as CSV.
pub fn pairs_csv(rows: &[PairRow]) -> String {
    let mut csv = format!("{PAIRS_HEADER}\n");
    for row in rows {
        let cells = [
            row.first.to_string(),
            row.second.to_string(),
            number(row.shift.map(|s| s.x)),
            number(row.shift.map(|s| s.y)),
            number(row.ratio),
            number(row.peak),
            row.fate.to_owned(),
            number(row.miss),
        ];
        let _ = writeln!(csv, "{}", cells.join(","));
    }
    csv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::correlation::Measured;
    use crate::placement::Pair;

    #[test]
    fn a_pair_without_a_shift_leaves_its_cells_empty() {
        let ties = [
            Tie {
                pair: Pair {
                    first: 0,
                    second: 1,
                },
                shift: Some(Measured {
                    shift: VectorPx::new(90.25, -1.5),
                    ratio: 12.0,
                    peak: 0.5,
                }),
                fate: Fate::Used { miss: 0.0126 },
            },
            Tie {
                pair: Pair {
                    first: 1,
                    second: 2,
                },
                shift: None,
                fate: Fate::Unsure,
            },
        ];
        let csv = pairs_csv(&pair_rows(&ties));
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], PAIRS_HEADER);
        assert_eq!(lines[1], "0,1,90.250,-1.500,12.000,0.500,used,0.013");
        assert_eq!(lines[2], "1,2,,,,,unsure,");
        assert_eq!(lines.len(), 3);
        for line in &lines {
            assert_eq!(line.split(',').count(), 8, "{line}");
        }
    }

    #[test]
    fn the_headers_name_every_cell() {
        assert_eq!(TILES_HEADER.split(',').count(), 11);
        assert!(!TILES_HEADER.contains(' '));
        let row = TileRow {
            tile: 2,
            frame: 7,
            site: 2,
            stage: PointUm::new(100.0, -50.0),
            at: PointPx::new(10.5, 3.0),
            by_stage: PointPx::new(10.0, 4.0),
        };
        let csv = tiles_csv(&[row]);
        let line = csv.lines().nth(1).unwrap();
        assert_eq!(
            line,
            "2,7,2,100.000,-50.000,10.500,3.000,10.000,4.000,0.500,-1.000"
        );
    }
}
