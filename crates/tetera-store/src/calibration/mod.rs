//! The calibration sets (ADR-0039, ADR-0045, P3.06): for each camera setup, its masters,
//! darks and a flat, and the colour the ISP applies (P3.07), in versions, the current one
//! and those before it. Ported from Tetera's `calibration.rs`, its model kept as ADR-0039
//! says: a set is a camera setup's, its index is a record in the settings store, and its
//! masters are files.
//!
//! - **The index** is the record `calibration.sets` ([`Sets`]), kept whole, written by the
//!   `dark` and `flat` workflows once a run succeeds (ADR-0039), and by `white_balance` and
//!   `colour_matrix` (P3.07, ADR-0046).
//! - **The colour part** is a white balance's gains and a colour matrix, each a few numbers
//!   kept in the index itself, with no file: each version keeps them from the one before,
//!   as it keeps its masters.
//! - **The masters** are files in the data root's `calibration\<set>\<version>\`, each
//!   written whole and flushed to the disk before the index names it. So a stop between the
//!   two leaves files unused, never an index without its files: the next version of that
//!   set clears its folder first.
//! - **Each run makes its set's next version,** numbered from 1, the parts it didn't measure
//!   kept from the version before, their files where they were measured. The current
//!   version is the newest. A version never changes once written.
//! - **Earlier versions are kept** to the number a run's settings say, the earliest going
//!   first, and their files with them once no version kept names them.
//! - **A part can be taken out** of the current set: [`Calibrations::take_out`] makes a
//!   version without it, which turns its correction off.
//! - **At open,** a part whose file is missing, or of another size than its pixels, is taken
//!   out of the sets as they are read, and [`Calibrations::recovered`] and the log say why.
//!   The index itself is left as it is until the next run writes it (ADR-0039).
//!
//! [`open`] is the assembly's entry point (ADR-0015): the server opens the sets once, at
//! start, and keeps them among the host's services, where the ISP reads them
//! (`tetera-nodes-isp`).
//!
//! ```
//! use std::sync::Arc;
//! use tetera_calibration::Setup;
//! use tetera_core::ManualClock;
//! use tetera_core::frame::{Binning, PixelFormat};
//! use tetera_node_api::{Channels, Image, Value};
//! use tetera_store::calibration::{MasterDark, Measurement};
//! use tetera_ui_api::MemorySettings;
//!
//! let folder = std::env::temp_dir().join(format!("tetera-calibration-doc-{}", std::process::id()));
//! let sets = tetera_store::calibration::open(
//!     &folder,
//!     Arc::new(MemorySettings::new()),
//!     Arc::new(ManualClock::default()),
//! )?;
//! assert_eq!(sets.folder(), folder);
//! let setup = Setup {
//!     camera: "A camera".into(),
//!     serial: None,
//!     mode: 0,
//!     format: PixelFormat::Mono8,
//!     binning: Binning::NONE,
//!     roi: None,
//!     width: 4,
//!     height: 2,
//!     objective: None,
//! };
//! assert!(sets.current(&setup).is_none(), "none before its first run");
//! let dark = MasterDark {
//!     exposure_ms: 20.0,
//!     gain: 1.0,
//!     pixels: Value::from(Image::filled(4, 2, Channels::One, 3u8)?),
//! };
//! let made = sets.record(&setup, Measurement::Darks(vec![(dark, serde_json::json!({}))]), 10)?;
//! assert_eq!(made.version.version, 1);
//! let found = made.version.dark_for(20.1, 1.0).expect("within 2 %");
//! assert_eq!(sets.master(made.set, &found.master)?.raster(), Some(found.master.raster));
//! # std::fs::remove_dir_all(&folder).ok();
//! # Ok::<(), tetera_core::Error>(())
//! ```

#[cfg(test)]
mod colour_tests;
mod files;
mod index;

pub use index::{
    ColourMatrixPart, DarkPart, EXPOSURE_TOLERANCE, FlatPart, Master, Measured, Part, Set, Sets,
    Version, WhiteBalancePart, same_gain,
};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_calibration::Setup;
use tetera_core::{Clock, Error, Result, UtcTime};
use tetera_node_api::Value;
use tetera_ui_api::SettingsStore;

/// A master dark a run measured: its pixels, and the exposure and gain of its frames.
#[derive(Debug, Clone)]
pub struct MasterDark {
    /// Its frames' exposure, ms.
    pub exposure_ms: f64,
    /// Their gain, as the camera's configuration has it: 1 where it sets none.
    pub gain: f64,
    /// Its pixels, in the frames' own kind: a raw mosaic, or an image.
    pub pixels: Value,
}

/// A master flat a run measured: its frames' mean, and their exposure and gain.
#[derive(Debug, Clone)]
pub struct MasterFlat {
    /// Its frames' exposure, ms.
    pub exposure_ms: f64,
    /// Their gain, as the camera's configuration has it: 1 where it sets none.
    pub gain: f64,
    /// Its pixels, in the frames' own kind: a raw mosaic, or an image.
    pub pixels: Value,
}

/// What a run measured, to make its set's next version of.
#[derive(Debug, Clone)]
pub enum Measurement {
    /// Master darks, each with its run's report: each replaces the set's dark of its gain
    /// whose exposure is within [`EXPOSURE_TOLERANCE`] of its own, and the others stay. A
    /// flat waiting for its dark takes the first of its exposure and gain.
    Darks(Vec<(MasterDark, serde_json::Value)>),
    /// A master flat, and the run's report: it is less the set's dark of its exposure and
    /// gain, if it has one, and waits for one if not.
    Flat(MasterFlat, serde_json::Value),
    /// A white balance's gains, red's, green's and blue's, and the run's report (P3.07): it
    /// replaces the set's, and the colour matrix stays.
    WhiteBalance([f64; 3], serde_json::Value),
    /// A colour matrix, and the run's report (P3.07): it replaces the set's.
    ColourMatrix(ColourMatrix, serde_json::Value),
}

/// A colour matrix a run fitted (P3.07): its rows, the corrected red, green and blue, each of
/// the balanced red, green and blue; and the gains of the white balance it was fitted after.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColourMatrix {
    /// Its rows.
    pub matrix: [[f64; 3]; 3],
    /// The white balance's gains its chart was balanced by.
    pub white_balance: [f64; 3],
}

/// A set's current version, and the set's number, which a master's file is found by.
#[derive(Debug, Clone, PartialEq)]
pub struct Current {
    /// The set's number.
    pub set: u32,
    /// Its current version.
    pub version: Arc<Version>,
}

/// The instrument's calibration sets: their masters in a folder, their index in the settings
/// store, their times from a clock. One is shared by the server's workflows, which record
/// versions, and the ISP's steps, which read the current ones as they run.
pub struct Calibrations {
    folder: PathBuf,
    settings: Arc<dyn SettingsStore>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    /// Held while a version is recorded: one at a time.
    recording: Mutex<()>,
}

/// The sets as they are read.
struct State {
    /// The index, less what didn't read.
    sets: Arc<Sets>,
    /// Each set's current version, by setup.
    current: Vec<(Setup, Current)>,
    /// How many versions have been recorded since the sets opened.
    changes: u64,
    /// The masters read, by their set and their file.
    masters: HashMap<(u32, Master), Value>,
    /// What was taken out of the index as it opened, and why.
    recovered: Vec<String>,
}

impl State {
    fn new(sets: Sets, recovered: Vec<String>) -> Self {
        let mut state = Self {
            sets: Arc::default(),
            current: Vec::new(),
            changes: 0,
            masters: HashMap::new(),
            recovered,
        };
        state.replace(sets);
        state
    }

    /// The sets now `sets`: their current versions found again, and the masters no version
    /// names let go.
    fn replace(&mut self, sets: Sets) {
        self.current = (sets.sets.iter())
            .filter_map(|s| {
                let version = Arc::new(s.current()?.clone());
                Some((s.setup.clone(), Current { set: s.id, version }))
            })
            .collect();
        let named: HashSet<(u32, Master)> = (sets.sets.iter())
            .flat_map(|s| {
                s.versions
                    .iter()
                    .flat_map(|v| v.masters().map(|m| (s.id, *m)))
            })
            .collect();
        self.masters.retain(|key, _| named.contains(key));
        self.sets = Arc::new(sets);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Calibrations {
    /// The folder the masters are kept in: the data root's `calibration`.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The settings store the sets' index is kept in.
    pub fn settings(&self) -> &Arc<dyn SettingsStore> {
        &self.settings
    }

    /// The clock the sets take their times from.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// The sets, as they are read: the index, less what didn't read as it opened.
    pub fn sets(&self) -> Arc<Sets> {
        lock(&self.state).sets.clone()
    }

    /// The current version of `setup`'s set: none before its first run. Each frame's steps
    /// ask, so it is quick: a lock, and a look through the sets.
    pub fn current(&self, setup: &Setup) -> Option<Current> {
        let state = lock(&self.state);
        let found = state.current.iter().find(|(s, _)| s == setup);
        found.map(|(_, current)| current.clone())
    }

    /// How many versions have been recorded since the sets opened: a step that saw the same
    /// count needn't look again.
    pub fn changes(&self) -> u64 {
        lock(&self.state).changes
    }

    /// What was taken out of the index as the sets opened, each with why: a part whose file
    /// is missing, or of another size than its pixels.
    pub fn recovered(&self) -> Vec<String> {
        lock(&self.state).recovered.clone()
    }

    /// The file of `master`, in set `set`.
    pub fn path(&self, set: u32, master: &Master) -> PathBuf {
        (self.folder.join(set.to_string()))
            .join(master.version.to_string())
            .join(master.file_name())
    }

    /// `master`'s pixels, of set `set`: read from its file the first time, and kept while a
    /// version kept names it.
    pub fn master(&self, set: u32, master: &Master) -> Result<Value> {
        if let Some(pixels) = lock(&self.state).masters.get(&(set, *master)) {
            return Ok(pixels.clone());
        }
        let pixels = files::read(&self.path(set, master), master)?;
        lock(&self.state)
            .masters
            .insert((set, *master), pixels.clone());
        Ok(pixels)
    }

    /// `setup`'s set's next version, from `measurement` and the current version's other
    /// parts, its earliest versions let go past `kept`, at least 1. Its masters' files are
    /// written first, then the index. The pixels must be of the setup's size.
    pub fn record(&self, setup: &Setup, measurement: Measurement, kept: usize) -> Result<Current> {
        match &measurement {
            Measurement::Darks(darks) => {
                if darks.is_empty() {
                    return Err(Error::invalid_argument("no master darks to record"));
                }
                for (dark, _) in darks {
                    fits(setup, &dark.pixels, "a master dark")?;
                    taken_at("a master dark", dark.exposure_ms, dark.gain)?;
                }
            }
            Measurement::Flat(flat, _) => {
                fits(setup, &flat.pixels, "a master flat")?;
                taken_at("a master flat", flat.exposure_ms, flat.gain)?;
            }
            Measurement::WhiteBalance(gains, _) => gained("a white balance", gains)?,
            Measurement::ColourMatrix(colour, _) => {
                gained("a colour matrix's white balance", &colour.white_balance)?;
                let entries = colour.matrix.iter().flatten();
                if let Some(e) = entries.copied().find(|e| !e.is_finite()) {
                    return Err(Error::invalid_argument(format!(
                        "a colour matrix's entries are finite, not {e}"
                    )));
                }
            }
        }
        self.next(setup, kept, |making| match measurement {
            Measurement::Darks(darks) => {
                for (dark, report) in darks {
                    let master = making.write(&dark.pixels)?;
                    let measured = making.measured(report);
                    let version = &mut making.version;
                    version.darks.retain(|d| {
                        !(same_gain(d.gain, dark.gain)
                            && (d.exposure_ms - dark.exposure_ms).abs()
                                <= EXPOSURE_TOLERANCE * dark.exposure_ms)
                    });
                    version.darks.push(DarkPart {
                        exposure_ms: dark.exposure_ms,
                        gain: dark.gain,
                        master,
                        measured,
                    });
                }
                // A flat waiting for its dark takes the first of its exposure and gain.
                let version = &mut making.version;
                if let Some(flat) = &version.flat
                    && flat.dark.is_none()
                {
                    let dark = version
                        .dark_for(flat.exposure_ms, flat.gain)
                        .map(|d| d.master);
                    version.flat.as_mut().expect("a flat").dark = dark;
                }
                Ok(())
            }
            Measurement::Flat(flat, report) => {
                let master = making.write(&flat.pixels)?;
                let measured = making.measured(report);
                let version = &mut making.version;
                let dark = version
                    .dark_for(flat.exposure_ms, flat.gain)
                    .map(|d| d.master);
                version.flat = Some(FlatPart {
                    exposure_ms: flat.exposure_ms,
                    gain: flat.gain,
                    master,
                    dark,
                    measured,
                });
                Ok(())
            }
            Measurement::WhiteBalance(gains, report) => {
                let measured = making.measured(report);
                making.version.white_balance = Some(WhiteBalancePart { gains, measured });
                Ok(())
            }
            Measurement::ColourMatrix(colour, report) => {
                let measured = making.measured(report);
                making.version.colour_matrix = Some(ColourMatrixPart {
                    matrix: colour.matrix,
                    white_balance: colour.white_balance,
                    measured,
                });
                Ok(())
            }
        })
    }

    /// `setup`'s set's next version without `part`, which turns its correction off, its
    /// earliest versions let go past `kept`, at least 1. Refused if the current version has
    /// none.
    pub fn take_out(&self, setup: &Setup, part: Part, kept: usize) -> Result<Current> {
        let current = self.current(setup).ok_or_else(|| {
            Error::not_found(format!(
                "this camera setup has no calibration set, so no {part} to take out"
            ))
        })?;
        if !current.version.has(part) {
            return Err(Error::not_found(format!(
                "the calibration set's current version, {}, has no {part} to take out",
                current.version.version
            )));
        }
        self.next(setup, kept, |making| {
            match part {
                Part::Darks => making.version.darks.clear(),
                Part::Flat => making.version.flat = None,
                Part::WhiteBalance => making.version.white_balance = None,
                Part::ColourMatrix => making.version.colour_matrix = None,
            }
            Ok(())
        })
    }

    /// Makes `setup`'s set's next version: the current one's parts, as `change` changes them
    /// and writes their files, recorded in the index, its earliest versions let go past
    /// `kept`.
    fn next(
        &self,
        setup: &Setup,
        kept: usize,
        change: impl FnOnce(&mut Making) -> Result<()>,
    ) -> Result<Current> {
        if kept == 0 {
            return Err(Error::invalid_argument(
                "a set keeps 1 version at least: its current one",
            ));
        }
        let _recording = lock(&self.recording);
        let mut sets = (*self.sets()).clone();
        let index = match sets.sets.iter().position(|s| s.setup == *setup) {
            Some(index) => index,
            None => {
                let id = self.unused_id(&sets);
                (sets.sets).push(Set {
                    id,
                    setup: setup.clone(),
                    versions: Vec::new(),
                });
                sets.sets.len() - 1
            }
        };
        let set = &mut sets.sets[index];
        let at = self.clock.utc();
        let number = set.versions.last().map_or(1, |v| v.version + 1);
        let mut version = (set.versions.last().cloned()).unwrap_or(Version {
            version: number,
            created: at,
            darks: Vec::new(),
            flat: None,
            white_balance: None,
            colour_matrix: None,
        });
        version.version = number;
        version.created = at;
        let folder = self
            .folder
            .join(set.id.to_string())
            .join(number.to_string());
        files::fresh(&folder)?;
        let mut making = Making {
            folder,
            at,
            version,
            next: 0,
        };
        if let Err(e) = change(&mut making) {
            let _ = std::fs::remove_dir_all(&making.folder);
            return Err(e);
        }
        set.versions.push(making.version);
        let excess = set.versions.len().saturating_sub(kept);
        set.versions.drain(..excess);
        let id = set.id;
        // The files are on the disk: now the index may name them.
        tetera_calibration::save(&*self.settings, &sets)
            .map_err(|e| e.context("keeping the calibration sets' index"))?;
        let current = {
            let mut state = lock(&self.state);
            state.replace(sets);
            state.changes += 1;
            (state.current.iter())
                .find(|(s, _)| s == setup)
                .map(|(_, c)| c.clone())
                .expect("the version just recorded")
        };
        self.collect(id);
        Ok(current)
    }

    /// A number for a new set: past every set's in the index, and every folder's under
    /// [`Calibrations::folder`], so that a new set's files never mix with those of a set
    /// the index lost.
    fn unused_id(&self, sets: &Sets) -> u32 {
        let indexed = sets.sets.iter().map(|s| s.id).max().unwrap_or(0);
        let on_disk = (std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten())
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
        indexed.max(on_disk) + 1
    }

    /// Removes set `set`'s files that no version kept names, and the folders they leave
    /// empty: only masters' files and versions' folders, by their names. A failure is the
    /// log's: the version is recorded either way.
    fn collect(&self, set: u32) {
        let sets = self.sets();
        let Some(kept) = sets.sets.iter().find(|s| s.id == set) else {
            return;
        };
        let named: HashSet<(u32, String)> = (kept.versions.iter())
            .flat_map(|v| v.masters().map(|m| (m.version, m.file_name())))
            .collect();
        let folder = self.folder.join(set.to_string());
        let Ok(versions) = std::fs::read_dir(&folder) else {
            return;
        };
        for entry in versions.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let Some(version) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            if !path.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                let ours = name.starts_with("master-") && name.ends_with(".raw");
                if ours
                    && !named.contains(&(version, name))
                    && let Err(e) = std::fs::remove_file(file.path())
                {
                    let path = file.path();
                    tracing::warn!(path = %path.display(), %e, "a calibration master no version names wasn't removed");
                }
            }
            // Removed only if it is empty now.
            let _ = std::fs::remove_dir(&path);
        }
    }
}

/// A version being made: its folder, its time, its parts, and its masters' next number.
struct Making {
    folder: PathBuf,
    at: UtcTime,
    version: Version,
    next: u32,
}

impl Making {
    /// Writes `pixels` as the version's next master, flushed to the disk.
    fn write(&mut self, pixels: &Value) -> Result<Master> {
        let master = Master {
            version: self.version.version,
            number: self.next,
            raster: files::raster_of(pixels)?,
        };
        self.next += 1;
        files::write(&self.folder.join(master.file_name()), pixels)?;
        Ok(master)
    }

    /// A part measured now, by this version, as `report` says.
    fn measured(&self, report: serde_json::Value) -> Measured {
        Measured {
            at: self.at,
            version: self.version.version,
            report,
        }
    }
}

/// Checks `what`'s frames were exposed for some time, at a gain.
fn taken_at(what: &str, exposure_ms: f64, gain: f64) -> Result<()> {
    if !(exposure_ms.is_finite() && exposure_ms > 0.0) {
        return Err(Error::invalid_argument(format!(
            "{what}'s exposure is above 0 ms, not {exposure_ms}"
        )));
    }
    if !gain.is_finite() {
        return Err(Error::invalid_argument(format!("{what}'s gain of {gain}")));
    }
    Ok(())
}

/// Checks `gains`, which `what` names, are each finite and above 0.
fn gained(what: &str, gains: &[f64; 3]) -> Result<()> {
    if gains.iter().all(|g| g.is_finite() && *g > 0.0) {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "{what}'s gains are each finite and above 0, not {gains:?}"
    )))
}

/// Checks `pixels`, which `what` names, are a master of `setup`'s frames' size.
fn fits(setup: &Setup, pixels: &Value, what: &str) -> Result<()> {
    let raster = files::raster_of(pixels)?;
    if (raster.width, raster.height) != (setup.width, setup.height) {
        return Err(Error::invalid_argument(format!(
            "{what} of {} × {} for a setup whose frames are {} × {}",
            raster.width, raster.height, setup.width, setup.height
        )));
    }
    Ok(())
}

impl std::fmt::Debug for Calibrations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Calibrations")
            .field("folder", &self.folder)
            .field("sets", &self.sets().sets.len())
            .finish_non_exhaustive()
    }
}

/// The calibration sets, their masters in `folder`, their index in `settings`, their times
/// from `clock`: the assembly's entry point, called once, at start. A part whose file is
/// missing, or of another size than its pixels, is taken out as they are read, and
/// [`Calibrations::recovered`] says why. A settings store that can't be read is the error.
pub fn open(
    folder: &Path,
    settings: Arc<dyn SettingsStore>,
    clock: Arc<dyn Clock>,
) -> Result<Arc<Calibrations>> {
    let mut sets = tetera_calibration::load::<Sets>(&*settings)
        .map_err(|e| e.context("reading the calibration sets' index"))?
        .unwrap_or_default();
    let recovered = recover(folder, &mut sets);
    Ok(Arc::new(Calibrations {
        folder: folder.to_owned(),
        settings,
        clock,
        state: Mutex::new(State::new(sets, recovered)),
        recording: Mutex::new(()),
    }))
}

/// Takes out of `sets` each part whose file under `folder` is missing, or of another size
/// than its pixels: what was taken out, and why, as the log says it.
fn recover(folder: &Path, sets: &mut Sets) -> Vec<String> {
    let mut notes = Vec::new();
    for set in &mut sets.sets {
        let path = |m: &Master| {
            (folder.join(set.id.to_string()))
                .join(m.version.to_string())
                .join(m.file_name())
        };
        // Each file once: a part kept from an earlier version names its file in each.
        let mut checked: HashMap<Master, std::result::Result<(), String>> = HashMap::new();
        let mut fine = |m: &Master| {
            (checked
                .entry(*m)
                .or_insert_with(|| files::check(&path(m), m)))
            .clone()
        };
        let mut lost: Vec<(String, Vec<u32>, String)> = Vec::new();
        let mut note = |what: String, version: u32, why: String| match lost
            .iter_mut()
            .find(|(w, _, y)| *w == what && *y == why)
        {
            Some((_, versions, _)) => versions.push(version),
            None => lost.push((what, vec![version], why)),
        };
        for version in &mut set.versions {
            let v = version.version;
            version.darks.retain(|d| match fine(&d.master) {
                Ok(()) => true,
                Err(why) => {
                    let what = format!("its dark at {} ms and a gain of {}", d.exposure_ms, d.gain);
                    note(what, v, why);
                    false
                }
            });
            if let Some(flat) = &version.flat
                && let Err(why) = fine(&flat.master)
            {
                note("its flat".to_owned(), v, why);
                version.flat = None;
            }
            if let Some(flat) = &mut version.flat
                && let Some(dark) = &flat.dark
                && let Err(why) = fine(dark)
            {
                let what = format!(
                    "its flat's dark, at {} ms and a gain of {}, which the flat waits for again,",
                    flat.exposure_ms, flat.gain
                );
                note(what, v, why);
                flat.dark = None;
            }
        }
        for (what, versions, why) in lost {
            let versions = match versions.as_slice() {
                [one] => format!("version {one}"),
                many => format!(
                    "versions {}",
                    many.iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            let said = format!(
                "calibration set {}: {what} is taken out of {versions}, as {why}",
                set.id
            );
            tracing::warn!("{said}");
            notes.push(said);
        }
    }
    notes
}
