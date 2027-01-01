//! What a scan gives back and keeps: its job's output, [`ScanOutput`]; its record,
//! `scan.json`, beside its frames, as microscope's scans kept theirs (P35), with the visits
//! and how the plan ended, which the dataset's metadata can't hold, as it is fixed when the
//! dataset begins (ADR-0051); and what its stitching did.

use crate::plan::{End, Site, Visit};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Id, StagePos, UtcTime};
use tetera_ext_api::data::Dataset;
use tetera_ext_api::data::card::Download;

/// The artifact the record is kept as.
pub const SCAN_JSON: &str = "scan.json";

/// What a scan's stitching did, once the scan had finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Stitching {
    /// It wasn't asked for.
    NotAsked,
    /// The scan took no image, so there was nothing to stitch.
    NothingTaken,
    /// `stitch` ran, and made what it says.
    Stitched {
        /// The stitched image's dataset, as `stitch` gave it, if it gave one.
        dataset: Option<Id<Dataset>>,
        /// What `stitch` said it did.
        summary: String,
    },
    /// No `stitch` is registered, so it was skipped.
    Skipped {
        /// Why, as the run said it.
        why: String,
    },
    /// `stitch` failed, and the scan is kept as it is.
    Failed {
        /// Why, as `stitch` said it.
        why: String,
    },
}

impl Stitching {
    /// What it did, in a few words, for the job's summary: none where it wasn't asked.
    pub fn says(&self) -> Option<&'static str> {
        match self {
            Self::NotAsked | Self::NothingTaken => None,
            Self::Stitched { .. } => Some("stitched"),
            Self::Skipped { .. } => Some("its stitching skipped, as no `stitch` is registered"),
            Self::Failed { .. } => Some("its stitching failed"),
        }
    }
}

/// What a scan counted, as it went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Counts {
    /// The images it took.
    pub images: u64,
    /// The sites it visited.
    pub sites: u64,
    /// The sites of glass it passed by.
    pub glass: u64,
    /// The sites where a focus wasn't found, autofocus failed, or the site's work failed.
    pub failures: u64,
}

/// What a run of a scan workflow that finished gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScanOutput {
    /// The scan's dataset: none if it took no image.
    pub dataset: Option<Id<Dataset>>,
    /// The images it took.
    pub images: u64,
    /// The sites it visited.
    pub sites: u64,
    /// The sites of glass it passed by.
    pub glass: u64,
    /// The sites where a focus wasn't found, autofocus failed, or the site's work failed.
    pub failures: u64,
    /// How long it took, s, from its start until the stage was back.
    pub seconds: f64,
    /// Why its plan ended.
    pub ended: Option<End>,
    /// What its stitching did.
    pub stitching: Stitching,
    /// What can be downloaded of it, its primary first, as its card has them.
    pub downloads: Vec<Download>,
}

impl ScanOutput {
    /// What it was, in a sentence, for the job's summary: `Scanned 6 sites, taking 6
    /// images in 1 min 12 s: every site was visited; stitched`.
    pub fn summary(&self) -> String {
        let mut said = format!(
            "Scanned {}, taking {} in {}",
            counted(self.sites, "site"),
            counted(self.images, "image"),
            took(self.seconds)
        );
        if self.glass > 0 {
            said += &format!(", passing {} of glass by", counted(self.glass, "site"));
        }
        if self.failures > 0 {
            said += &format!(", {} failing", counted(self.failures, "site"));
        }
        if let Some(ended) = &self.ended {
            said += &format!(": {}", ended.says());
        }
        if let Some(stitched) = self.stitching.says() {
            said += &format!("; {stitched}");
        }
        said
    }
}

/// How a scan ended, as its record says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// Its plan ended.
    Finished,
    /// It was cancelled.
    Cancelled,
    /// Something failed.
    Failed,
}

/// A scan's record, `scan.json`: what it was asked, where it began, what its plan was and
/// what each site gave, how its plan ended, and how the scan ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScanRecord {
    /// The workflow that ran it, by its ID.
    pub workflow: String,
    /// Its settings, as it ran with them.
    pub settings: serde_json::Value,
    /// Where the stage was as it began, µm, in the workflows' frame: where it went back to.
    pub start: StagePos,
    /// The calibration set its frames were taken under, `{"set", "version"}`, or none.
    pub calibration: Option<serde_json::Value>,
    /// When it began.
    pub began: UtcTime,
    /// When it ended, the stage back.
    pub ended: UtcTime,
    /// Its plan's sites, where the plan knew them before the first.
    pub sites: Option<Vec<Site>>,
    /// Each site visited, in order, with what it gave.
    pub visits: Vec<Visit>,
    /// Why its plan ended, if it did.
    pub plan_ended: Option<End>,
    /// How the scan ended.
    pub result: Ending,
    /// Why, where it was cancelled or failed.
    pub why: Option<String>,
    /// What it counted.
    pub counts: Counts,
}

/// `n` of `what`, as a sentence says it: `1 image`, `6 images`.
pub fn counted(n: u64, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// `seconds` as a sentence says it: `12.3 s`, `1 min 12 s`, `2 h 5 min`.
pub fn took(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 60.0 {
        return format!("{seconds:.1} s");
    }
    let whole = seconds.round() as u64;
    let (h, m, s) = (whole / 3_600, whole / 60 % 60, whole % 60);
    match h {
        0 => format!("{m} min {s} s"),
        h => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn output() -> ScanOutput {
        ScanOutput {
            dataset: None,
            images: 6,
            sites: 6,
            glass: 0,
            failures: 0,
            seconds: 72.4,
            ended: Some(End::AllVisited),
            stitching: Stitching::NotAsked,
            downloads: Vec::new(),
        }
    }

    #[test]
    fn the_summary_says_what_was_taken_how_long_it_took_and_why_it_ended() {
        let said = output().summary();
        assert!(
            said.starts_with("Scanned 6 sites, taking 6 images in 1 min 12 s: "),
            "{said}"
        );
        let histo = ScanOutput {
            images: 1,
            sites: 9,
            glass: 7,
            failures: 1,
            seconds: 9.25,
            ended: Some(End::Surrounded),
            stitching: Stitching::Skipped { why: "none".into() },
            ..output()
        };
        let said = histo.summary();
        assert!(said.contains("taking 1 image in 9.2 s"), "{said}");
        assert!(
            said.contains("passing 7 sites of glass by, 1 site failing"),
            "{said}"
        );
        assert!(
            said.ends_with("; its stitching skipped, as no `stitch` is registered"),
            "{said}"
        );
    }

    #[test]
    fn the_times_and_counts_read_as_a_sentence_says_them() {
        assert_eq!(took(0.04), "0.0 s");
        assert_eq!(took(59.94), "59.9 s");
        assert_eq!(took(60.0), "1 min 0 s");
        assert_eq!(took(7_530.0), "2 h 5 min");
        assert_eq!(counted(0, "image"), "0 images");
        assert_eq!(counted(1, "site"), "1 site");
    }

    #[test]
    fn the_stitching_serialises_by_its_outcome() {
        let stitched = Stitching::Stitched {
            dataset: None,
            summary: "Stitched".into(),
        };
        let value = serde_json::to_value(&stitched).unwrap();
        assert_eq!(
            value,
            json!({"outcome": "stitched", "dataset": null, "summary": "Stitched"})
        );
        let skipped = serde_json::to_value(Stitching::Skipped { why: "no".into() }).unwrap();
        assert_eq!(skipped["outcome"], "skipped");
        assert_eq!(
            serde_json::to_value(Stitching::NotAsked).unwrap(),
            json!({"outcome": "not_asked"})
        );
    }
}
