//! The sets' colour part (P3.07): a white balance and a colour matrix, recorded, kept from
//! version to version as the masters are, and taken out.

use super::*;
use serde_json::json;
use tetera_core::frame::{Binning, PixelFormat};
use tetera_core::{ErrorKind, ManualClock};
use tetera_node_api::{Channels, Image};
use tetera_ui_api::MemorySettings;

/// The sets in a folder of the test's own, emptied first.
fn sets(name: &str) -> (Arc<Calibrations>, PathBuf) {
    let folder =
        std::env::temp_dir().join(format!("tetera-store-colour-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let settings = Arc::new(MemorySettings::new());
    let sets = open(&folder, settings, Arc::new(ManualClock::default())).unwrap();
    (sets, folder)
}

fn setup() -> Setup {
    Setup {
        camera: "A colour camera".into(),
        serial: None,
        mode: 0,
        format: PixelFormat::Rgb8,
        binning: Binning::NONE,
        roi: None,
        width: 4,
        height: 2,
        objective: None,
    }
}

fn darks() -> Measurement {
    let dark = MasterDark {
        exposure_ms: 20.0,
        gain: 1.0,
        pixels: Value::from(Image::filled(4, 2, Channels::Three, 3u8).unwrap()),
    };
    Measurement::Darks(vec![(dark, json!({}))])
}

const GAINS: [f64; 3] = [1.0, 1.25, 2.5];

const MATRIX: ColourMatrix = ColourMatrix {
    matrix: [[1.6, -0.5, -0.1], [-0.2, 1.4, -0.2], [0.0, -0.4, 1.4]],
    white_balance: GAINS,
};

#[test]
fn the_colour_part_is_recorded_kept_and_taken_out_as_the_masters_are() {
    let (sets, folder) = sets("kept");
    let ours = setup();
    sets.record(&ours, darks(), 10).unwrap();
    let report = json!({"levels": [0.6, 0.6, 0.6]});
    let v2 = sets
        .record(&ours, Measurement::WhiteBalance(GAINS, report.clone()), 10)
        .unwrap();
    let balance = v2.version.white_balance.as_ref().unwrap();
    assert_eq!(balance.gains, GAINS);
    assert_eq!(
        (balance.measured.version, &balance.measured.report),
        (2, &report)
    );
    assert!(v2.version.has(Part::Darks) && v2.version.has(Part::WhiteBalance));
    assert!(!v2.version.has(Part::ColourMatrix));
    let v3 = sets
        .record(&ours, Measurement::ColourMatrix(MATRIX, json!({})), 10)
        .unwrap();
    let matrix = v3.version.colour_matrix.as_ref().unwrap();
    assert_eq!(
        (matrix.matrix, matrix.white_balance),
        (MATRIX.matrix, GAINS)
    );
    assert_eq!(matrix.measured.version, 3);
    // A new white balance leaves the matrix, and a new dark leaves both, as they were.
    let again = [1.0, 1.5, 3.0];
    let v4 = sets
        .record(&ours, Measurement::WhiteBalance(again, json!({})), 10)
        .unwrap();
    assert_eq!(v4.version.white_balance.as_ref().unwrap().gains, again);
    assert_eq!(v4.version.colour_matrix, v3.version.colour_matrix);
    let v5 = sets.record(&ours, darks(), 10).unwrap();
    assert_eq!(v5.version.white_balance, v4.version.white_balance);
    assert_eq!(v5.version.colour_matrix, v3.version.colour_matrix);
    assert_eq!(
        v5.version.masters().count(),
        1,
        "a colour part names no file"
    );
    // Each taken out alone.
    let v6 = sets.take_out(&ours, Part::WhiteBalance, 10).unwrap();
    assert!(!v6.version.has(Part::WhiteBalance) && v6.version.has(Part::ColourMatrix));
    let v7 = sets.take_out(&ours, Part::ColourMatrix, 10).unwrap();
    assert!(!v7.version.has(Part::ColourMatrix) && v7.version.has(Part::Darks));
    let e = sets.take_out(&ours, Part::ColourMatrix, 10).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert!(
        e.message()
            .contains("version, 7, has no colour matrix to take out"),
        "{e}"
    );
    // Read again from the store, as the next start does.
    let reopened = open(&folder, sets.settings().clone(), sets.clock().clone()).unwrap();
    let current = reopened.current(&ours).unwrap();
    assert_eq!(current.version, v7.version);
    assert_eq!(reopened.sets().of(&ours).unwrap().versions[3], *v4.version);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn an_index_without_a_colour_part_reads_and_writes_as_it_did_before_it() {
    let (sets, folder) = sets("before");
    let v1 = sets.record(&setup(), darks(), 10).unwrap();
    let json = serde_json::to_value(&*v1.version).unwrap();
    let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["version", "created", "darks", "flat"], "{json}");
    let read: Version = serde_json::from_value(json).unwrap();
    assert_eq!(read, *v1.version);
    let v2 = sets
        .record(&setup(), Measurement::WhiteBalance(GAINS, json!({})), 10)
        .unwrap();
    let json = serde_json::to_value(&*v2.version).unwrap();
    assert_eq!(json["white_balance"]["gains"], json!(GAINS), "{json}");
    assert_eq!(
        serde_json::from_value::<Version>(json).unwrap(),
        *v2.version
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn gains_and_entries_that_arent_numbers_or_not_above_zero_are_refused_and_change_nothing() {
    let (sets, folder) = sets("refused");
    let ours = setup();
    let first = sets.record(&ours, darks(), 10).unwrap();
    let refused = |m: Measurement| {
        let e = sets.record(&ours, m, 10).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        e.message().to_owned()
    };
    let e = refused(Measurement::WhiteBalance([1.0, 0.0, 2.0], json!({})));
    assert!(
        e.contains("a white balance's gains are each finite and above 0"),
        "{e}"
    );
    refused(Measurement::WhiteBalance([1.0, f64::NAN, 2.0], json!({})));
    let mut matrix = MATRIX;
    matrix.matrix[1][2] = f64::INFINITY;
    let e = refused(Measurement::ColourMatrix(matrix, json!({})));
    assert!(e.contains("entries are finite, not inf"), "{e}");
    let mut matrix = MATRIX;
    matrix.white_balance[0] = -1.0;
    let e = refused(Measurement::ColourMatrix(matrix, json!({})));
    assert!(e.contains("a colour matrix's white balance's gains"), "{e}");
    assert_eq!(sets.current(&ours).unwrap(), first);
    let _ = std::fs::remove_dir_all(&folder);
}
