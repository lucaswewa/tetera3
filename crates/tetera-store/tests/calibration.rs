//! The calibration sets (P3.06), ported from Tetera's `calibration/tests.rs` and made a
//! camera setup's: versions made by each run, their other parts kept; darks replaced by
//! exposure and gain; masters read back, and after the sets reopen; versions kept and
//! pruned, their files with them; a stop between the files and the index survived; an
//! index without its files recovered, saying why; and a part taken out.

use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tetera_calibration::Setup;
use tetera_core::frame::{BayerPattern, Binning, PixelFormat};
use tetera_core::{Error, ErrorKind, ManualClock, Result};
use tetera_node_api::{Channels, Image, Mosaic, Sites, Value};
use tetera_store::calibration::{
    Calibrations, Current, MasterDark, MasterFlat, Measurement, Part, Sets, open,
};
use tetera_ui_api::{MemorySettings, OwnerId, SettingsStore, Stored};

/// A folder of the test's own, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tetera-calibration-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn calibration(&self) -> PathBuf {
        self.0.join("calibration")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A settings store in memory that refuses to write while told to, as a stop would leave
/// the index unwritten.
#[derive(Default)]
struct Settings {
    kept: MemorySettings,
    refuse: AtomicBool,
}

impl SettingsStore for Settings {
    fn load(&self, owner: &OwnerId) -> Result<Option<Stored>> {
        self.kept.load(owner)
    }

    fn update(
        &self,
        owner: &OwnerId,
        change: &mut dyn FnMut(Option<Stored>) -> Result<Option<Stored>>,
    ) -> Result<Option<Stored>> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(Error::hardware("the settings' disk is gone"));
        }
        self.kept.update(owner, change)
    }

    fn owners(&self) -> Result<Vec<OwnerId>> {
        self.kept.owners()
    }
}

/// The sets in `scratch`, their index in `settings`.
fn sets_in(scratch: &Scratch, settings: &Arc<Settings>) -> Arc<Calibrations> {
    open(
        &scratch.calibration(),
        settings.clone(),
        Arc::new(ManualClock::default()),
    )
    .unwrap()
}

/// The simulator's camera, set up at `width × height` sites of 12-bit RGGB.
fn setup(width: u32, height: u32) -> Setup {
    Setup {
        camera: "Tetera Simulated camera".into(),
        serial: Some("SIM-1".into()),
        mode: 0,
        format: PixelFormat::bayer16(BayerPattern::Rggb, 12).unwrap(),
        binning: Binning::NONE,
        roi: None,
        width,
        height,
        objective: Some("10x".into()),
    }
}

/// A 12-bit RGGB mosaic of 8 × 6 sites from `base`.
fn mosaic(base: u16) -> Value {
    let sites = (0..48u16).map(|k| base + k % 7).collect();
    let sites = Image::new(8, 6, Channels::One, sites).unwrap();
    Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, sites).unwrap())
}

fn dark(ms: f64, gain: f64, base: u16) -> (MasterDark, serde_json::Value) {
    let dark = MasterDark {
        exposure_ms: ms,
        gain,
        pixels: mosaic(base),
    };
    (dark, json!({"hot": base}))
}

/// A flat of `pixels` at 7 ms, an exposure none of these tests' darks has unless it says.
fn flat_of(pixels: Value, report: serde_json::Value) -> Measurement {
    let flat = MasterFlat {
        exposure_ms: 7.0,
        gain: 1.0,
        pixels,
    };
    Measurement::Flat(flat, report)
}

/// The file of each master of `current`, darks then flat.
fn files(sets: &Calibrations, current: &Current) -> Vec<PathBuf> {
    (current.version.masters())
        .map(|m| sets.path(current.set, m))
        .collect()
}

/// The names under `folder`, in order.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = (std::fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn each_run_makes_the_next_version_keeping_the_rest() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    assert_eq!(sets.current(&ours), None, "none before the first");
    let darks = vec![dark(5.0, 1.0, 100), dark(5.0, 2.0, 200)];
    let v1 = sets.record(&ours, Measurement::Darks(darks), 10).unwrap();
    assert_eq!(
        (v1.set, v1.version.version, v1.version.darks.len()),
        (1, 1, 2)
    );
    assert_eq!(v1.version.darks[0].measured.report["hot"], 100);
    let flat = flat_of(mosaic(900), json!({"level": 0.6}));
    let v2 = sets.record(&ours, flat, 10).unwrap();
    assert_eq!(v2.version.version, 2);
    assert_eq!(
        v2.version.darks, v1.version.darks,
        "the darks kept, their files version 1's"
    );
    assert_eq!(v2.version.flat.as_ref().unwrap().master.version, 2);
    assert_eq!(sets.current(&ours), Some(v2.clone()), "the newest");
    assert_eq!(sets.changes(), 2);
    // Another setup's are its own: another objective, another binning.
    let other = Setup {
        objective: Some("20x".into()),
        ..ours.clone()
    };
    let o1 = sets.record(&other, Measurement::Darks(vec![dark(5.0, 1.0, 50)]), 10);
    let o1 = o1.unwrap();
    assert_eq!((o1.set, o1.version.version), (2, 1));
    assert_eq!(sets.current(&ours), Some(v2), "untouched");
    let binned = Setup {
        binning: Binning { x: 2, y: 2 },
        ..ours.clone()
    };
    assert_eq!(sets.current(&binned), None);
    // A version never changes once written: version 1 is as it was, in the index.
    let index = sets.sets();
    let set = index.of(&ours).unwrap();
    assert_eq!(set.versions.len(), 2);
    assert_eq!(
        (set.versions[0].darks.len(), set.versions[0].flat.is_none()),
        (2, true)
    );
    // The index is the record `calibration.sets`, and reads back as it was written.
    let stored = tetera_calibration::load::<Sets>(&*settings)
        .unwrap()
        .unwrap();
    assert_eq!(stored, *index);
}

#[test]
fn a_dark_replaces_the_one_for_its_exposure_and_gain_and_masters_read_back() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    let first = vec![dark(5.0, 1.0, 100), dark(5.0, 2.0, 200)];
    sets.record(&ours, Measurement::Darks(first), 10).unwrap();
    // 5 ms at gain 1 again, and 20 ms: the first replaced, the second added.
    let again = vec![dark(5.0, 1.0, 300), dark(20.0, 1.0, 400)];
    let v2 = sets.record(&ours, Measurement::Darks(again), 10).unwrap();
    assert_eq!(v2.version.darks.len(), 3);
    let at_5ms = v2.version.dark_for(5.0, 1.0).unwrap();
    assert_eq!(
        sets.master(v2.set, &at_5ms.master).unwrap(),
        mosaic(300),
        "the new one"
    );
    assert_eq!(at_5ms.master.version, 2);
    let gain_2 = v2.version.dark_for(5.0, 2.0).unwrap();
    assert_eq!(
        sets.master(v2.set, &gain_2.master).unwrap(),
        mosaic(200),
        "kept from 1"
    );
    assert_eq!(gain_2.master.version, 1);
    // A frame's dark is within 2 % of its exposure, the nearest first; none past it.
    assert_eq!(v2.version.dark_for(5.09, 1.0).unwrap().exposure_ms, 5.0);
    assert_eq!(v2.version.dark_for(19.7, 1.0).unwrap().exposure_ms, 20.0);
    assert!(v2.version.dark_for(5.2, 1.0).is_none(), "4 % off");
    assert!(
        v2.version.dark_for(20.0, 2.0).is_none(),
        "no dark at that gain"
    );
    // Reopened: the same sets, and their masters.
    drop(sets);
    let reopened = sets_in(&scratch, &settings);
    assert_eq!(reopened.current(&ours), Some(v2.clone()));
    assert!(reopened.recovered().is_empty());
    let read = reopened.master(v2.set, &at_5ms.master).unwrap();
    assert_eq!(read, mosaic(300));
    // Within 2 % of an exposure is that exposure's: 5.05 ms replaces 5 ms.
    let near = vec![dark(5.05, 1.0, 500)];
    let v3 = reopened
        .record(&ours, Measurement::Darks(near), 10)
        .unwrap();
    assert_eq!(v3.version.darks.len(), 3, "{:?}", v3.version.darks);
    assert_eq!(v3.version.dark_for(5.0, 1.0).unwrap().exposure_ms, 5.05);
}

#[test]
fn masters_of_every_kind_read_back_as_they_were_written() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let words: Vec<u16> = (0..4 * 3 * 3).map(|k| 1_000 + k * 37).collect();
    let bytes: Vec<u8> = (0..4 * 3).map(|k| 3 + k as u8).collect();
    let sites: Vec<u8> = (0..4 * 3).map(|k| 200 - k as u8).collect();
    let padded = Image::with_stride(4, 3, Channels::One, 6, vec![9u16; 6 * 3]).unwrap();
    let eight = Sites::from(Image::new(4, 3, Channels::One, sites).unwrap());
    let kinds = [
        (
            "rgb16",
            Value::from(Image::new(4, 3, Channels::Three, words).unwrap()),
        ),
        (
            "mono8",
            Value::from(Image::new(4, 3, Channels::One, bytes).unwrap()),
        ),
        ("mono16, padded", Value::from(padded)),
        (
            "bayer8",
            Value::Raw(Mosaic::new(BayerPattern::Gbrg, 8, eight).unwrap()),
        ),
    ];
    for (n, (what, pixels)) in kinds.into_iter().enumerate() {
        let ours = Setup {
            mode: n as u32,
            ..setup(4, 3)
        };
        let made = sets.record(&ours, flat_of(pixels.clone(), json!({})), 2);
        let made = made.unwrap();
        let master = made.version.flat.as_ref().unwrap().master;
        assert_eq!(Some(master.raster), pixels.raster(), "{what}");
        let path = sets.path(made.set, &master);
        let len = std::fs::metadata(&path).unwrap().len();
        assert_eq!(len, master.bytes(), "{what}: packed, without the padding");
        let reopened = sets_in(&scratch, &settings);
        assert_eq!(
            reopened.master(made.set, &master).unwrap(),
            pixels,
            "{what}"
        );
    }
}

#[test]
fn what_isnt_a_master_of_the_setup_is_refused_before_anything_is_written() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(16, 6);
    let refused = |m: Measurement, kept: usize| sets.record(&ours, m, kept).unwrap_err();
    let e = refused(Measurement::Darks(vec![dark(5.0, 1.0, 1)]), 10);
    assert_eq!(
        e.message(),
        "a master dark of 8 × 6 for a setup whose frames are 16 × 6"
    );
    let e = refused(flat_of(Value::Scalar(1.0), json!({})), 10);
    assert!(
        e.message()
            .starts_with("a master is a raw mosaic, or an image"),
        "{e}"
    );
    let e = refused(Measurement::Darks(Vec::new()), 10);
    assert_eq!(e.message(), "no master darks to record");
    let ours = setup(8, 6);
    let refused = |m: Measurement, kept: usize| sets.record(&ours, m, kept).unwrap_err();
    let (mut never, report) = dark(5.0, 1.0, 1);
    never.exposure_ms = 0.0;
    let e = refused(Measurement::Darks(vec![(never, report)]), 10);
    assert_eq!(e.message(), "a master dark's exposure is above 0 ms, not 0");
    let e = refused(Measurement::Darks(vec![dark(5.0, 1.0, 1)]), 0);
    assert_eq!(
        e.message(),
        "a set keeps 1 version at least: its current one"
    );
    assert!(sets.sets().sets.is_empty());
    assert_eq!(
        names(&scratch.calibration()),
        Vec::<String>::new(),
        "no file written"
    );
}

#[test]
fn versions_are_kept_to_the_number_asked_and_their_files_go_with_them() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    // Version 1: darks at 5 and 20 ms. Then three flats, two versions kept.
    let darks = vec![dark(5.0, 1.0, 100), dark(20.0, 1.0, 400)];
    sets.record(&ours, Measurement::Darks(darks), 2).unwrap();
    for (n, base) in [700u16, 800, 900].into_iter().enumerate() {
        let made = sets.record(&ours, flat_of(mosaic(base), json!({})), 2);
        assert_eq!(made.unwrap().version.version, n as u32 + 2);
    }
    let index = sets.sets();
    let set = index.of(&ours).unwrap();
    let kept: Vec<u32> = set.versions.iter().map(|v| v.version).collect();
    assert_eq!(kept, [3, 4], "the earliest let go");
    // Version 1's folder keeps its darks, which versions 3 and 4 name; version 2's flat
    // went with it, and so did its folder.
    let folder = scratch.calibration().join("1");
    assert_eq!(names(&folder), ["1", "3", "4"]);
    assert_eq!(names(&folder.join("1")), ["master-0.raw", "master-1.raw"]);
    assert_eq!(names(&folder.join("3")), ["master-0.raw"]);
    let current = sets.current(&ours).unwrap();
    for path in files(&sets, &current) {
        assert!(path.is_file(), "{}", path.display());
    }
    // A new dark at 5 ms replaces version 1's: once no version kept names version 1's
    // 5 ms dark, its file goes, and its 20 ms dark's stays.
    let v5 = sets
        .record(&ours, Measurement::Darks(vec![dark(5.0, 1.0, 150)]), 2)
        .unwrap();
    assert_eq!(v5.version.version, 5);
    let index = sets.sets();
    let kept: Vec<u32> = (index.of(&ours).unwrap().versions.iter())
        .map(|v| v.version)
        .collect();
    assert_eq!(kept, [4, 5]);
    assert_eq!(names(&folder), ["1", "4", "5"]);
    assert_eq!(
        names(&folder.join("1")),
        ["master-0.raw", "master-1.raw"],
        "version 4 names both"
    );
    let v6 = sets
        .record(&ours, Measurement::Darks(vec![dark(20.0, 1.0, 450)]), 1)
        .unwrap();
    assert_eq!(v6.version.version, 6);
    assert_eq!(
        names(&folder),
        ["4", "5", "6"],
        "version 6 keeps 4's flat and 5's dark"
    );
}

#[test]
fn a_stop_between_the_files_and_the_index_leaves_the_files_unused() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    let v1 = sets
        .record(&ours, Measurement::Darks(vec![dark(5.0, 1.0, 100)]), 10)
        .unwrap();
    // The index can't be written: the run fails, and its version is never named.
    settings.refuse.store(true, Ordering::SeqCst);
    let flat = flat_of(mosaic(900), json!({}));
    let e = sets.record(&ours, flat, 10).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert!(
        e.to_string()
            .contains("keeping the calibration sets' index"),
        "{e}"
    );
    let stray = scratch
        .calibration()
        .join("1")
        .join("2")
        .join("master-0.raw");
    assert!(stray.is_file(), "the flat's file was written first");
    assert_eq!(
        sets.current(&ours),
        Some(v1.clone()),
        "the sets as they were"
    );
    // Reopened, as after a stop: the index is version 1's, and it reads.
    settings.refuse.store(false, Ordering::SeqCst);
    let reopened = sets_in(&scratch, &settings);
    assert_eq!(reopened.current(&ours), Some(v1));
    assert!(
        reopened.recovered().is_empty(),
        "{:?}",
        reopened.recovered()
    );
    // The next run takes version 2 again, its folder cleared first.
    std::fs::write(stray.with_file_name("master-7.raw"), b"left by the stop").unwrap();
    std::fs::write(stray.with_file_name("partial.tmp"), b"and this").unwrap();
    let v2 = reopened
        .record(&ours, flat_of(mosaic(800), json!({})), 10)
        .unwrap();
    assert_eq!(v2.version.version, 2);
    let flat = v2.version.flat.as_ref().unwrap().master;
    assert_eq!(reopened.master(v2.set, &flat).unwrap(), mosaic(800));
    assert_eq!(names(stray.parent().unwrap()), ["master-0.raw"]);
}

#[test]
fn an_index_without_its_files_is_recovered_saying_why() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    let darks = vec![dark(5.0, 1.0, 100), dark(20.0, 1.0, 400)];
    sets.record(&ours, Measurement::Darks(darks), 10).unwrap();
    let v2 = sets
        .record(&ours, flat_of(mosaic(900), json!({})), 10)
        .unwrap();
    // The 5 ms dark's file is lost, and the flat's cut short.
    let [five, _twenty, flat] = files(&sets, &v2).try_into().unwrap();
    std::fs::remove_file(&five).unwrap();
    std::fs::write(&flat, [0u8; 10]).unwrap();
    drop(sets);
    let reopened = sets_in(&scratch, &settings);
    let current = reopened.current(&ours).unwrap();
    assert_eq!(current.version.darks.len(), 1);
    assert_eq!(current.version.darks[0].exposure_ms, 20.0);
    assert!(current.version.flat.is_none());
    let recovered = reopened.recovered();
    assert_eq!(recovered.len(), 2, "{recovered:?}");
    assert_eq!(
        recovered[0],
        format!(
            "calibration set 1: its dark at 5 ms and a gain of 1 is taken out of versions 1, 2, \
             as its file {} is missing",
            five.display()
        )
    );
    assert_eq!(
        recovered[1],
        format!(
            "calibration set 1: its flat is taken out of version 2, as its file {} is 10 bytes, \
             not the 96 its pixels take",
            flat.display()
        )
    );
    // The index is left as it was, for the next run to write without them.
    let stored = tetera_calibration::load::<Sets>(&*settings)
        .unwrap()
        .unwrap();
    assert_eq!(stored.sets[0].versions[1].darks.len(), 2);
    let v3 = reopened
        .record(&ours, Measurement::Darks(vec![dark(50.0, 1.0, 1)]), 10)
        .unwrap();
    let stored = tetera_calibration::load::<Sets>(&*settings)
        .unwrap()
        .unwrap();
    assert_eq!(stored.sets[0].versions[2], *v3.version);
    let exposures: Vec<f64> = v3.version.darks.iter().map(|d| d.exposure_ms).collect();
    assert_eq!(exposures, [20.0, 50.0]);
    assert!(
        reopened
            .master(v3.set, &v2.version.flat.as_ref().unwrap().master)
            .is_err()
    );
}

#[test]
fn a_part_taken_out_turns_off_and_the_rest_stay() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    let e = sets.take_out(&ours, Part::Flat, 10).unwrap_err();
    assert_eq!(
        e.message(),
        "this camera setup has no calibration set, so no flat to take out"
    );
    sets.record(&ours, Measurement::Darks(vec![dark(5.0, 1.0, 100)]), 10)
        .unwrap();
    let v2 = sets
        .record(&ours, flat_of(mosaic(900), json!({})), 10)
        .unwrap();
    let v3 = sets.take_out(&ours, Part::Flat, 10).unwrap();
    assert_eq!(v3.version.version, 3);
    assert!(v3.version.flat.is_none());
    assert_eq!(v3.version.darks, v2.version.darks);
    let e = sets.take_out(&ours, Part::Flat, 10).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.message(),
        "the calibration set's current version, 3, has no flat to take out"
    );
    let v4 = sets.take_out(&ours, Part::Darks, 10).unwrap();
    assert!(!v4.version.has(Part::Darks) && !v4.version.has(Part::Flat));
    // Version 2 still has its flat, as a version never changes once written.
    let index = sets.sets();
    assert!(index.of(&ours).unwrap().versions[1].flat.is_some());
    assert_eq!(
        names(&scratch.calibration().join("1")),
        ["1", "2"],
        "no folders of their own"
    );
}

#[test]
fn an_index_of_another_version_is_missing_and_a_new_set_keeps_clear_of_its_files() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let owner = OwnerId::new("calibration.sets").unwrap();
    let future = Stored::new(99, json!({"sets": [{"id": 1}]})).unwrap();
    settings.save(&owner, future).unwrap();
    let left = scratch.calibration().join("1").join("1");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("master-0.raw"), b"another server's").unwrap();
    let sets = sets_in(&scratch, &settings);
    assert!(
        sets.sets().sets.is_empty(),
        "taken as missing, never migrated"
    );
    let made = sets.record(
        &setup(8, 6),
        Measurement::Darks(vec![dark(5.0, 1.0, 1)]),
        10,
    );
    assert_eq!(made.unwrap().set, 2, "past the folder left");
    assert!(
        left.join("master-0.raw").is_file(),
        "never another set's to remove"
    );
}

#[test]
fn a_flat_is_less_the_dark_of_its_exposure_and_waits_for_one_if_there_is_none() {
    let scratch = Scratch::new();
    let settings = Arc::new(Settings::default());
    let sets = sets_in(&scratch, &settings);
    let ours = setup(8, 6);
    let at_20ms = |pixels| {
        let flat = MasterFlat {
            exposure_ms: 20.0,
            gain: 1.0,
            pixels,
        };
        Measurement::Flat(flat, json!({}))
    };
    let v1 = sets.record(&ours, at_20ms(mosaic(900)), 10).unwrap();
    assert_eq!(
        v1.version.flat.as_ref().unwrap().dark,
        None,
        "no dark yet: it waits"
    );
    let v2 = sets
        .record(&ours, Measurement::Darks(vec![dark(5.0, 1.0, 100)]), 10)
        .unwrap();
    assert_eq!(
        v2.version.flat.as_ref().unwrap().dark,
        None,
        "not of its exposure"
    );
    let v3 = sets
        .record(&ours, Measurement::Darks(vec![dark(20.2, 2.0, 200)]), 10)
        .unwrap();
    assert_eq!(
        v3.version.flat.as_ref().unwrap().dark,
        None,
        "not of its gain"
    );
    let v4 = sets
        .record(&ours, Measurement::Darks(vec![dark(20.2, 1.0, 300)]), 10)
        .unwrap();
    let its = v4.version.dark_for(20.0, 1.0).unwrap().master;
    assert_eq!(
        v4.version.flat.as_ref().unwrap().dark,
        Some(its),
        "within 2 %: taken"
    );
    // A later dark of its exposure is the library's; the flat keeps the one it took.
    let v5 = sets
        .record(&ours, Measurement::Darks(vec![dark(20.0, 1.0, 400)]), 10)
        .unwrap();
    assert_eq!(v5.version.flat.as_ref().unwrap().dark, Some(its));
    assert_ne!(v5.version.dark_for(20.0, 1.0).unwrap().master, its);
    // The darks taken out, the flat keeps its own, and its file.
    let v6 = sets.take_out(&ours, Part::Darks, 1).unwrap();
    assert!(v6.version.darks.is_empty());
    assert_eq!(v6.version.flat.as_ref().unwrap().dark, Some(its));
    assert_eq!(sets.master(v6.set, &its).unwrap(), mosaic(300));
    // A new flat is less the set's dark of its exposure, when it has one.
    let v7 = sets
        .record(&ours, Measurement::Darks(vec![dark(20.0, 1.0, 500)]), 10)
        .unwrap();
    let v8 = sets.record(&ours, at_20ms(mosaic(950)), 10).unwrap();
    let newest = v7.version.dark_for(20.0, 1.0).unwrap().master;
    assert_eq!(v8.version.flat.as_ref().unwrap().dark, Some(newest));
    // Its dark's file lost, the flat waits again, and the set says why.
    std::fs::remove_file(sets.path(v8.set, &newest)).unwrap();
    let reopened = sets_in(&scratch, &settings);
    let current = reopened.current(&ours).unwrap();
    let flat = current.version.flat.as_ref().unwrap();
    assert_eq!((flat.dark, current.version.darks.len()), (None, 0));
    let recovered = reopened.recovered();
    assert_eq!(recovered.len(), 2, "{recovered:?}");
    assert!(
        recovered[1].starts_with(
            "calibration set 1: its flat's dark, at 20 ms and a gain of 1, which the flat waits \
             for again, is taken out of version 8, as its file"
        ),
        "{recovered:?}"
    );
}
