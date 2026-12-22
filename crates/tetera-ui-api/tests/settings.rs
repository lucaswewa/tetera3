//! Settings through a store: a migration from each older version, typed values and values
//! checked against a schema alone, one value set at a time, and every way a read or a write
//! is refused.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tetera_core::{Error, ErrorKind};
use tetera_ui_api::{
    MemorySettings, OwnerId, Settings, SettingsSchema, SettingsStore, Stored, Values,
};

/// A camera's settings at version 3.
///
/// - Version 1 had `exposure_us`, in µs, and `gain`, a factor.
/// - Version 2 kept exposure in ms, as `exposure_ms`.
/// - Version 3 kept gain in dB, as `gain_db`, and added `binning`, which its default
///   stands for.
#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Camera {
    exposure_ms: f64,
    gain_db: f64,
    binning: u8,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            exposure_ms: 10.0,
            gain_db: 0.0,
            binning: 1,
        }
    }
}

fn take(values: &mut Values, name: &str) -> Result<f64, Error> {
    (values.remove(name).and_then(|v| v.as_f64()))
        .ok_or_else(|| Error::invalid_argument(format!("{name} should be a number")))
}

fn settings() -> Settings {
    Settings::typed::<Camera>(3)
        .unwrap()
        .migration(1, |mut values| {
            let us = take(&mut values, "exposure_us")?;
            values.insert("exposure_ms".into(), json!(us / 1000.0));
            Ok(values)
        })
        .migration(2, |mut values| {
            let factor = take(&mut values, "gain")?;
            values.insert("gain_db".into(), json!(20.0 * factor.log10()));
            Ok(values)
        })
}

fn camera() -> OwnerId {
    OwnerId::new("camera").unwrap()
}

fn stored(version: u32, values: Value) -> Stored {
    Stored::new(version, values).unwrap()
}

#[test]
fn settings_written_in_each_older_version_read_as_this_one() {
    let written = [
        stored(1, json!({"exposure_us": 2500, "gain": 10.0})),
        stored(2, json!({"exposure_ms": 2.5, "gain": 10.0})),
        stored(3, json!({"exposure_ms": 2.5, "gain_db": 20.0})),
    ];
    settings().check_migrations().unwrap();
    for kept in written {
        let version = kept.version;
        let store = MemorySettings::new();
        store.save(&camera(), kept).unwrap();
        let read: Camera = settings().read_as(&store, &camera()).unwrap();
        let expected = Camera {
            exposure_ms: 2.5,
            gain_db: 20.0,
            binning: 1,
        };
        assert_eq!(read, expected, "from version {version}");
        let now = store.load(&camera()).unwrap().unwrap();
        assert_eq!(
            now.version, 3,
            "written back once migrated, from version {version}"
        );
    }
}

#[test]
fn nothing_kept_reads_as_the_defaults_and_writes_nothing() {
    let store = MemorySettings::new();
    let read: Camera = settings().read_as(&store, &camera()).unwrap();
    assert_eq!(read, Camera::default());
    assert_eq!(store.owners().unwrap(), []);
}

#[test]
fn a_failing_migration_names_its_version_and_changes_nothing() {
    let store = MemorySettings::new();
    let kept = stored(1, json!({"exposure_us": "long"}));
    store.save(&camera(), kept.clone()).unwrap();
    let err = settings().read(&store, &camera()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        err.to_string(),
        "reading camera's settings: migrating settings from version 1: exposure_us should be \
         a number"
    );
    assert_eq!(store.load(&camera()).unwrap(), Some(kept));
}

#[test]
fn a_newer_version_or_a_missing_migration_is_refused() {
    let store = MemorySettings::new();
    store.save(&camera(), stored(4, json!({}))).unwrap();
    let err = settings().read(&store, &camera()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert!(
        err.to_string()
            .ends_with("settings written in version 4 can't be read as version 3")
    );

    let gappy = Settings::typed::<Camera>(3)
        .unwrap()
        .migration(2, Ok)
        .migration(3, Ok);
    let err = gappy.check_migrations().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Internal);
    assert_eq!(
        err.message(),
        "settings at version 3 have migrations wrong: none from version 1, one from version \
         3, which isn't older"
    );
    store.save(&camera(), stored(1, json!({}))).unwrap();
    let err = gappy.read(&store, &camera()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Internal);
    assert!(
        err.to_string()
            .ends_with("no migration of settings from version 1")
    );
}

#[test]
fn one_value_is_set_in_one_step_and_checked() {
    let store = MemorySettings::new();
    store
        .save(
            &camera(),
            stored(2, json!({"exposure_ms": 5.0, "gain": 1.0})),
        )
        .unwrap();
    let after = settings()
        .set(&store, &camera(), "binning", json!(2))
        .unwrap();
    assert_eq!(
        Value::Object(after),
        json!({"exposure_ms": 5.0, "gain_db": 0.0, "binning": 2})
    );
    let kept = store.load(&camera()).unwrap().unwrap();
    assert_eq!(kept.version, 3, "set migrates what it changes");

    let refused = [
        (
            "binning",
            json!("two"),
            "invalid type: string \"two\", expected u8",
        ),
        (
            "binning",
            json!(300),
            "invalid value: integer `300`, expected u8",
        ),
        ("gain", json!(1.0), "no setting is named gain"),
    ];
    for (name, value, why) in refused {
        let err = settings().set(&store, &camera(), name, value).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert_eq!(err.message(), why);
        assert_eq!(
            store.load(&camera()).unwrap().unwrap(),
            kept,
            "a refused set changed it"
        );
    }
}

#[test]
fn writing_replaces_every_value_and_reset_returns_to_the_defaults() {
    let store = MemorySettings::new();
    let values = |v: Value| v.as_object().unwrap().clone();
    settings()
        .write(&store, &camera(), values(json!({"gain_db": 6.0})))
        .unwrap();
    let read: Camera = settings().read_as(&store, &camera()).unwrap();
    assert_eq!(read.gain_db, 6.0);
    assert_eq!(
        read.exposure_ms, 10.0,
        "the defaults stand for what a write leaves out"
    );

    let err = (settings().write(&store, &camera(), values(json!({"gian_db": 6.0})))).unwrap_err();
    assert_eq!(
        err.to_string(),
        "writing camera's settings: no setting is named gian_db"
    );

    settings().reset(&store, &camera()).unwrap();
    assert_eq!(store.load(&camera()).unwrap(), None);
    let read: Camera = settings().read_as(&store, &camera()).unwrap();
    assert_eq!(read, Camera::default());
}

#[test]
fn a_check_refuses_what_a_write_refuses_and_keeps_nothing() {
    let store = MemorySettings::new();
    let values = |v: Value| v.as_object().unwrap().clone();
    let settings = settings();
    settings
        .check(&values(json!({"gain_db": 6.0})))
        .expect("the defaults stand for what it leaves out");
    let refused = [
        (json!({"gian_db": 6.0}), "no setting is named gian_db"),
        (
            json!({"binning": 300}),
            "invalid value: integer `300`, expected u8",
        ),
    ];
    for (given, why) in refused {
        let err = settings.check(&values(given.clone())).unwrap_err();
        assert_eq!(
            (err.kind(), err.message()),
            (ErrorKind::InvalidArgument, why)
        );
        let written = settings
            .write(&store, &camera(), values(given))
            .unwrap_err();
        assert_eq!(
            written.to_string(),
            format!("writing camera's settings: {why}")
        );
    }
    assert_eq!(store.load(&camera()).unwrap(), None, "nothing is kept");
}

#[test]
fn settings_given_as_a_schema_alone_check_names_and_drop_what_they_dont_know() {
    let schema = tetera_ui_api::SettingsSchema::new(
        1,
        json!({"type": "object", "properties": {"speed": {"type": "number"}, "note": {}}}),
        json!({"speed": 1.0}),
    )
    .unwrap();
    let settings = Settings::new(schema);
    let store = MemorySettings::new();
    let owner = OwnerId::new("wf.scan").unwrap();
    store
        .save(&owner, stored(1, json!({"speed": 2.0, "gone": true})))
        .unwrap();
    let read = settings.read(&store, &owner).unwrap();
    assert_eq!(
        Value::Object(read),
        json!({"speed": 2.0}),
        "an unknown name is left out"
    );
    let after = settings
        .set(&store, &owner, "note", json!("by hand"))
        .unwrap();
    assert_eq!(
        Value::Object(after),
        json!({"speed": 2.0, "note": "by hand"})
    );
    assert!(settings.set(&store, &owner, "other", json!(1)).is_err());
}

/// Settings given as a JSON Schema alone, as an extension written in Python gives them.
fn scan() -> Settings {
    let schema = SettingsSchema::new(
        1,
        json!({
            "type": "object",
            "properties": {
                "speed": {"type": "number", "exclusiveMinimum": 0, "maximum": 10},
                "axes": {"type": "array", "items": {"enum": ["x", "y", "z"]}, "uniqueItems": true},
                "note": {},
            },
            "required": ["speed"],
        }),
        json!({"speed": 1.0, "axes": ["x", "y"]}),
    )
    .unwrap();
    Settings::new(schema)
}

#[test]
fn settings_given_as_a_schema_alone_have_their_values_checked_against_it() {
    let store = MemorySettings::new();
    let owner = OwnerId::new("wf.scan").unwrap();
    let values = |v: Value| v.as_object().unwrap().clone();
    let settings = scan();
    settings.check(&Values::new()).expect("the defaults pass");
    let good = json!({"speed": 2.5, "axes": ["z"], "note": [1, "a"]});
    settings.write(&store, &owner, values(good)).unwrap();
    let kept = store.load(&owner).unwrap();

    let refused = [
        (
            json!({"speed": "fast"}),
            "the values have 1 problem: /speed: it is a string, not a number",
        ),
        (
            json!({"speed": 0}),
            "the values have 1 problem: /speed: it is 0, and must be more than 0",
        ),
        (
            json!({"speed": 11, "axes": ["x", "w", "x"]}),
            "the values have 3 problems: /speed: it is 11, more than its most, 10; \
             /axes/1: it is \"w\", not `\"x\"`, `\"y\"` or `\"z\"`; /axes: it has an item twice",
        ),
    ];
    for (given, why) in refused {
        let err = settings.check(&values(given.clone())).unwrap_err();
        assert_eq!(
            (err.kind(), err.message()),
            (ErrorKind::InvalidArgument, why)
        );
        let written = settings.write(&store, &owner, values(given)).unwrap_err();
        assert_eq!(
            written.to_string(),
            format!("writing wf.scan's settings: {why}")
        );
    }
    let set = settings
        .set(&store, &owner, "speed", json!(-1))
        .unwrap_err();
    assert_eq!(
        (set.kind(), set.message()),
        (
            ErrorKind::InvalidArgument,
            "the values have 1 problem: /speed: it is -1, and must be more than 0"
        )
    );
    assert_eq!(store.load(&owner).unwrap(), kept, "nothing refused is kept");
}

#[test]
fn a_schema_outside_the_subset_and_defaults_it_refuses_are_the_owners_mistake() {
    let values = |v: Value| v.as_object().unwrap().clone();
    let given = |schema, defaults| Settings::new(SettingsSchema::new(1, schema, defaults).unwrap());
    // Broken on purpose: a keyword the check doesn't support, and a default of the wrong type.
    let patterned = given(
        json!({"type": "object", "properties": {"name": {"type": "string", "pattern": "^a"}}}),
        json!({"name": "a"}),
    );
    let wrong = given(
        json!({"type": "object", "properties": {"speed": {"type": "number"}}}),
        json!({"speed": "fast"}),
    );
    let unchecked = "the settings' schema can't be checked: `pattern` at `#/properties/name` is \
                     outside the subset of JSON Schema this check supports";
    let cases = [
        (&patterned, json!({"name": "b"}), unchecked),
        // Refused whole, so not even a value the rest of it would take passes.
        (&patterned, json!({}), unchecked),
        (
            &wrong,
            json!({"speed": 2.0}),
            "the settings' defaults fail their own schema: /speed: it is a string, not a number",
        ),
    ];
    for (settings, given, why) in cases {
        let err = settings.check(&values(given.clone())).unwrap_err();
        assert_eq!(
            (err.kind(), err.message()),
            (ErrorKind::Internal, why),
            "{given}"
        );
        // Found without any value, as the registries look for it.
        let found = settings.check_schema().unwrap_err();
        assert_eq!((found.kind(), found.message()), (ErrorKind::Internal, why));
    }
    scan()
        .check_schema()
        .expect("a schema within the subset, and defaults it takes");
    settings()
        .check_schema()
        .expect("typed settings are checked by their type");
}
