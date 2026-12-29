//! The sets' index: the record `calibration.sets` (ADR-0039, ADR-0045), each camera setup's
//! set, its versions and their parts. Each master's pixels are a file of the version that
//! measured it, which the index names. Ported from Tetera's `calibration.rs`, its model kept
//! with one change: a set is a camera setup's, not an objective's, as ADR-0039 says.

use serde::{Deserialize, Serialize};
use tetera_calibration::{Record, Setup};
use tetera_core::UtcTime;
use tetera_node_api::Raster;

/// A dark is a frame's when its exposure is within this share of the frame's: 2 %, as
/// Tetera's dark library took it.
pub const EXPOSURE_TOLERANCE: f64 = 0.02;

/// The sets' index, kept whole in the settings store as `calibration.sets`: written by the
/// `dark` and `flat` workflows once a run succeeds, after the masters' files, and by P3.07's
/// `white_balance` and `colour_matrix`. Nothing else writes it.
///
/// A field added with a default keeps [`Record::VERSION`]; any other change to its shape
/// takes the next, and a record of another version is taken as missing (ADR-0039).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sets {
    /// Each camera setup's set, in the order of their first versions.
    pub sets: Vec<Set>,
}

impl Record for Sets {
    const OWNER: &'static str = "calibration.sets";
    const VERSION: u32 = 1;
}

impl Sets {
    /// The set of `setup`: the one whose setup is `setup` exactly. Another setup's is
    /// stale for it (ADR-0039).
    pub fn of(&self, setup: &Setup) -> Option<&Set> {
        self.sets.iter().find(|s| s.setup == *setup)
    }
}

/// A camera setup's calibration, in versions: the masters of its camera, mode, format,
/// binning, region and objective, as `tetera-calibration`'s [`Setup`] has them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
    /// Its number, from 1, which names its folder: `calibration\<id>\`.
    pub id: u32,
    /// The setup it was measured in.
    pub setup: Setup,
    /// Its versions, oldest first: the last is its current one. Each run makes the next,
    /// and the earliest go once there are more than the run's settings keep.
    pub versions: Vec<Version>,
}

impl Set {
    /// Its current version: its newest.
    pub fn current(&self) -> Option<&Version> {
        self.versions.last()
    }
}

/// One version of a set: what one run made, and the parts it kept from the version before.
/// A version never changes once written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    /// Its number in its set, from 1, which names its folder: `calibration\<set>\<version>\`.
    pub version: u32,
    /// When it was made.
    pub created: UtcTime,
    /// Its master darks, a library by exposure and gain.
    #[serde(default)]
    pub darks: Vec<DarkPart>,
    /// Its master flat, less its dark.
    #[serde(default)]
    pub flat: Option<FlatPart>,
    /// Its white balance (P3.07): left out of the index while it has none, as an index
    /// written before P3.07 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white_balance: Option<WhiteBalancePart>,
    /// Its colour matrix (P3.07), left out as its white balance is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour_matrix: Option<ColourMatrixPart>,
}

impl Version {
    /// The dark for frames exposed for `exposure_ms` at `gain`: of that gain, its exposure
    /// within [`EXPOSURE_TOLERANCE`] of theirs, the nearest first. None if none is.
    pub fn dark_for(&self, exposure_ms: f64, gain: f64) -> Option<&DarkPart> {
        let near = |d: &&DarkPart| d.matches(exposure_ms, gain);
        let off = |d: &DarkPart| (d.exposure_ms - exposure_ms).abs();
        (self.darks.iter().filter(near)).min_by(|a, b| off(a).total_cmp(&off(b)))
    }

    /// Whether it has `part`.
    pub fn has(&self, part: Part) -> bool {
        match part {
            Part::Darks => !self.darks.is_empty(),
            Part::Flat => self.flat.is_some(),
            Part::WhiteBalance => self.white_balance.is_some(),
            Part::ColourMatrix => self.colour_matrix.is_some(),
        }
    }

    /// Every master it names: its darks', then its flat's, then the flat's dark's, which is
    /// one of its darks' or one its darks no longer have. Its colour parts name none: each is
    /// a few numbers, kept in the index itself.
    pub fn masters(&self) -> impl Iterator<Item = &Master> {
        let darks = self.darks.iter().map(|d| &d.master);
        let flat = self
            .flat
            .iter()
            .flat_map(|f| std::iter::once(&f.master).chain(&f.dark));
        darks.chain(flat)
    }
}

/// A part of a version, as a run takes it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// The master darks, all of them.
    Darks,
    /// The master flat.
    Flat,
    /// The white balance (P3.07).
    WhiteBalance,
    /// The colour matrix (P3.07).
    ColourMatrix,
}

impl std::fmt::Display for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Part::Darks => "darks",
            Part::Flat => "flat",
            Part::WhiteBalance => "white balance",
            Part::ColourMatrix => "colour matrix",
        })
    }
}

/// A master dark: the mean of frames taken with no light, at its exposure and gain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DarkPart {
    /// Its frames' exposure, ms.
    pub exposure_ms: f64,
    /// Their gain, as the camera's configuration has it: 1 where it sets none.
    pub gain: f64,
    /// Its pixels.
    pub master: Master,
    /// How it was measured.
    pub measured: Measured,
}

impl DarkPart {
    /// Whether it is the dark of frames exposed for `exposure_ms` at `gain`: of that gain,
    /// its exposure within [`EXPOSURE_TOLERANCE`] of theirs.
    pub fn matches(&self, exposure_ms: f64, gain: f64) -> bool {
        same_gain(self.gain, gain)
            && (self.exposure_ms - exposure_ms).abs() <= EXPOSURE_TOLERANCE * exposure_ms
    }
}

/// Whether two gains are one: equal, but for the rounding of their decimals.
pub fn same_gain(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// A master flat: the mean of frames of an even, lit field, and the dark it is less, which
/// the steps take out of it as they read it, making its gains. It is kept as its frames'
/// mean, with its exposure and gain, so that a flat taken before its dark, as P3.09's wizard
/// takes them and as an instrument with no light to switch off must, applies once a dark of
/// its exposure and gain is taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlatPart {
    /// Its frames' exposure, ms.
    pub exposure_ms: f64,
    /// Their gain, as the camera's configuration has it: 1 where it sets none.
    pub gain: f64,
    /// Its pixels: its frames' mean, the dust that moved with the slide between its two
    /// places left out.
    pub master: Master,
    /// The master dark it is less: its set's dark of its exposure and gain when it was
    /// taken, or the first taken since. None until then, and its correction is off.
    pub dark: Option<Master>,
    /// How it was measured.
    pub measured: Measured,
}

/// A white balance (P3.07): each colour's gain, which brings an empty, lit view's colours
/// to one level. The ISP's step `white_balance` applies it to the mosaic, after the dark and
/// the flat, or to an RGB camera's image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhiteBalancePart {
    /// Red's, green's and blue's gains, as factors, the least of them 1: so no colour is
    /// lessened, and a colour at full scale stays there.
    pub gains: [f64; 3],
    /// How it was measured.
    pub measured: Measured,
}

/// A colour matrix (P3.07): the corrected red, green and blue, each a row over the balanced
/// red, green and blue, fitted to a colour chart's patches. The ISP's step `colour_matrix`
/// applies it to the image demosaicing makes, or to an RGB camera's, after its white
/// balance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColourMatrixPart {
    /// Its rows: the corrected red's, green's and blue's, each of the balanced red, green and
    /// blue.
    pub matrix: [[f64; 3]; 3],
    /// The gains of the white balance its chart was balanced by, as it was fitted: the set's
    /// then. It applies after whatever white balance the set has now, which keeps a white
    /// white, as its rows each sum to about 1.
    pub white_balance: [f64; 3],
    /// How it was measured.
    pub measured: Measured,
}

/// A master's pixels: a file in the folder of the version that measured it,
/// `calibration\<set>\<version>\master-<number>.raw`, its samples little-endian, its rows
/// packed, a mosaic's sites or an image's pixels as its raster says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Master {
    /// The version whose folder holds it: the one that measured it, which a later version
    /// keeps it from.
    pub version: u32,
    /// Its number in that folder.
    pub number: u32,
    /// What its pixels are: a raw mosaic, or an image, and their size.
    pub raster: Raster,
}

impl Master {
    /// Its file's name in its version's folder: `master-0.raw`.
    pub fn file_name(&self) -> String {
        format!("master-{}.raw", self.number)
    }

    /// The bytes its file holds.
    pub fn bytes(&self) -> u64 {
        let r = &self.raster;
        let samples = u64::from(r.width) * u64::from(r.height) * r.channels().count() as u64;
        samples * r.sample().bytes() as u64
    }
}

/// When and how a part was measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// When.
    pub at: UtcTime,
    /// The version that measured it.
    pub version: u32,
    /// What its run found, as it said: its workflow's report, for the app to show.
    pub report: serde_json::Value,
}
