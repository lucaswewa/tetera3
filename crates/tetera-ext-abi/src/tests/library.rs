//! A library's table checked and described as `load` does, each refusal saying why: with
//! tables made by hand, and with the tests' own extension through the glue `export!` uses.
//!
//! Ported from Tetera's `tetera-ext/src/tests/loader.rs`, its refusals of a table.

use super::crafted::{self, Describe, describing, description, scalar_node};
use super::{CALC, Calc, about};
use crate::abi::{ExtensionTable, Header, Status};
use serde_json::json;
use tetera_core::{Error, ErrorKind};
use tetera_ext_api::devices::DeviceDescriptor;
use tetera_ext_api::semver::{Version, VersionReq};
use tetera_ext_api::ui::SettingsSchema;
use tetera_ext_api::workflow::Role;
use tetera_ext_api::{About, Extension, Provides, Registrar};
use tetera_node_api::{Backends, PortType};

/// The test extension's table, through the glue, in a slot of its own.
fn calc() -> *const ExtensionTable {
    crate::__table!(|| -> Box<dyn Extension> { Box::new(Calc) })
}

/// What `from` refused, which must be an invalid argument naming the extension and the
/// crafted library: said after them.
fn refused(error: Error) -> String {
    assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
    let named = r"extension `org.example.crafted`'s library `C:\crafted\crafted.dll` ";
    let said = error.to_string();
    (said.strip_prefix(named))
        .unwrap_or_else(|| panic!("{said:?} names the extension and its library"))
        .to_owned()
}

/// The crafted library, `org.example.crafted`, described as `json` says.
fn described(json: serde_json::Value) -> Result<crate::Library, Error> {
    describing(Describe::Gives(json.to_string()));
    crafted::from(about("org.example.crafted"), &crafted::TABLE)
}

#[test]
fn a_library_is_its_extension_registering_its_nodes_as_proxies() {
    let library = crafted::from(about(CALC), calc()).unwrap();
    assert_eq!(
        library.path(),
        std::path::Path::new(r"C:\crafted\crafted.dll")
    );
    let ids: Vec<(&str, String)> = (library.nodes().iter())
        .map(|d| (d.id.as_ref(), d.version.to_string()))
        .collect();
    assert_eq!(
        ids,
        [
            ("calc.add", "1.0.0".into()),
            ("calc.copy", "1.0.0".into()),
            ("calc.fail", "1.0.0".into()),
            ("calc.keep", "1.0.0".into()),
            ("calc.panic", "1.0.0".into()),
            ("calc.scale", "1.0.0".into()),
            ("calc.table", "1.0.0".into()),
            ("calc.tally", "1.0.0".into())
        ]
    );
    assert_eq!(library.about(), about(CALC));
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let scale = registrar
        .nodes()
        .get("calc.scale", &Version::new(1, 0, 0))
        .unwrap();
    assert_eq!(scale.by, CALC);
    // The descriptor is the library's, its parameters' schema too.
    let schema = serde_json::to_value(&scale.item.descriptor().parameters).unwrap();
    assert_eq!(schema["properties"]["factor"]["type"], "number");
    assert!(!scale.item.descriptor().stateful);
}

#[test]
fn what_a_library_registers_is_checked_against_its_manifests_provides() {
    let library = crafted::from(about(CALC), calc()).unwrap();
    let nodes = |ids: &[&str]| {
        let mut provides = Provides::default();
        provides.nodes = ids.iter().map(|&id| id.to_owned()).collect();
        provides
    };
    let all = [
        "calc.tally",
        "calc.add",
        "calc.copy",
        "calc.fail",
        "calc.keep",
        "calc.panic",
        "calc.scale",
        "calc.table",
    ];
    library.check(&nodes(&all)).unwrap();
    // Sets: in any order, and an ID named twice is one.
    library
        .check(&nodes(&[&all[..], &["calc.add"]].concat()))
        .unwrap();
    let missing = library.check(&nodes(&all[1..])).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        missing.to_string(),
        r#"extension `org.example.calc`'s library `C:\crafted\crafted.dll` doesn't register what its manifest provides: it registers nodes ["calc.add", "calc.copy", "calc.fail", "calc.keep", "calc.panic", "calc.scale", "calc.table", "calc.tally"], and its manifest provides ["calc.add", "calc.copy", "calc.fail", "calc.keep", "calc.panic", "calc.scale", "calc.table"]"#
    );
    let mut more = nodes(&all);
    more.workflows = vec!["calc.walk".into()];
    more.card_types = vec!["calc.card".into()];
    let e = library.check(&more).unwrap_err().to_string();
    assert!(
        e.ends_with(
            r#"doesn't register what its manifest provides: it registers workflows [], and its manifest provides ["calc.walk"]; it registers card types [], and its manifest provides ["calc.card"]"#
        ),
        "{e}"
    );
}

#[test]
fn a_table_that_isnt_abi_1s_is_refused_before_anything_else_of_it_is_read() {
    let crafted = || about("org.example.crafted");
    let none = crafted::from(crafted(), std::ptr::null()).unwrap_err();
    assert_eq!(
        refused(none),
        "gave no table from `tetera_extension`: making its extension panicked"
    );
    /// A table of ABI 2, of which ABI 1 knows the version alone.
    #[repr(C)]
    struct Abi2 {
        abi: u32,
    }
    static ABI_2: Abi2 = Abi2 { abi: 2 };
    let abi2 = crafted::from(crafted(), (&raw const ABI_2).cast()).unwrap_err();
    assert_eq!(
        refused(abi2),
        "is built for ABI 2, and this Tetera loads ABI 1"
    );
    static SHORT: ExtensionTable = ExtensionTable {
        header: Header { abi: 1, size: 32 },
        ..crafted::TABLE
    };
    let short = crafted::from(crafted(), &raw const SHORT).unwrap_err();
    assert_eq!(
        refused(short),
        "has a table of 32 bytes, and ABI 1's has at least 112: it is built against an older \
         ABI 1, and must be built again"
    );
    // One built before P2.12, whose table ends at `release`, is built again too.
    static P2_10B: ExtensionTable = ExtensionTable {
        header: Header { abi: 1, size: 40 },
        ..crafted::TABLE
    };
    let older = crafted::from(crafted(), &raw const P2_10B).unwrap_err();
    assert!(refused(older).starts_with("has a table of 40 bytes, and ABI 1's has at least 112"));
    // And one built before P2.25, whose table ends at `cancel`.
    static P2_12: ExtensionTable = ExtensionTable {
        header: Header { abi: 1, size: 80 },
        ..crafted::TABLE
    };
    let older = crafted::from(crafted(), &raw const P2_12).unwrap_err();
    assert!(refused(older).starts_with("has a table of 80 bytes, and ABI 1's has at least 112"));
    // A longer one is a later ABI 1's, whose functions this Tetera doesn't call.
    static LONGER: ExtensionTable = ExtensionTable {
        header: Header { abi: 1, size: 120 },
        ..crafted::TABLE
    };
    describing(Describe::Gives(
        description(&crafted(), json!([])).to_string(),
    ));
    assert!(crafted::from(crafted(), &raw const LONGER).is_ok());
}

#[test]
fn a_description_that_isnt_given_or_isnt_abi_1s_is_refused() {
    let crafted = || about("org.example.crafted");
    describing(Describe::Nothing);
    let nothing = crafted::from(crafted(), &crafted::TABLE).unwrap_err();
    assert_eq!(refused(nothing), "described nothing");
    describing(Describe::Twice(
        description(&crafted(), json!([])).to_string(),
    ));
    let twice = crafted::from(crafted(), &crafted::TABLE).unwrap_err();
    assert_eq!(twice.kind(), ErrorKind::Internal);
    assert!(
        twice
            .message()
            .ends_with("can't describe itself: it gave its description twice"),
        "the host's refusal, though the library answered OK: {twice}"
    );
    let not = described(json!({ "about": crafted(), "frames": [] })).unwrap_err();
    let said = refused(not);
    assert!(
        said.starts_with("gave a description that isn't ABI 1's: unknown field `frames`"),
        "{said}"
    );
    // One built for a later 1.x, which describes what this Tetera doesn't read, is refused by
    // its range first, naming both versions.
    let later = crafted().needs(VersionReq::parse("^1.2").unwrap());
    let not = described(json!({ "about": later, "frames": [] })).unwrap_err();
    assert_eq!(
        refused(not),
        "is refused: it needs the extension API ^1.2, and this Tetera offers 1.1.0"
    );
    // And one built for the alpha, whatever it describes.
    let alpha = crafted().needs(VersionReq::parse("^1.0.0-alpha.2").unwrap());
    let not = described(json!({ "about": alpha, "frames": [] })).unwrap_err();
    assert_eq!(
        refused(not),
        "is refused: it needs the extension API ^1.0.0-alpha.2, and this Tetera offers 1.1.0: \
         it is built for a prerelease, and must be built again for ^1.1"
    );
    // One built against 1.0, which asks for `^1.0`, is taken: 1.1 only adds (ADR-0047).
    let older = crafted().needs(VersionReq::parse("^1.0").unwrap());
    describing(Describe::Gives(description(&older, json!([])).to_string()));
    let library = crafted::from(older, &crafted::TABLE).unwrap();
    assert_eq!(library.about().extension_api.to_string(), "^1.0");
}

#[test]
fn a_library_that_fails_to_describe_itself_says_why_in_its_own_kind() {
    let crafted = || about("org.example.crafted");
    describing(Describe::Fails(
        r#"{"kind":"busy","message":"its device is in use","context":["opening"]}"#,
        Status::FAILED,
    ));
    let busy = crafted::from(crafted(), &crafted::TABLE).unwrap_err();
    assert_eq!(busy.kind(), ErrorKind::Busy);
    assert_eq!(
        busy.to_string(),
        r"extension `org.example.crafted`'s library `C:\crafted\crafted.dll` can't describe itself: opening: its device is in use"
    );
    describing(Describe::Fails("it panicked: somewhere", Status::PANICKED));
    let panicked = crafted::from(crafted(), &crafted::TABLE).unwrap_err();
    assert_eq!(panicked.kind(), ErrorKind::Internal);
    assert!(
        panicked
            .message()
            .ends_with("can't describe itself: it panicked: somewhere")
    );
    describing(Describe::Fails("why", Status(3)));
    let other = crafted::from(crafted(), &crafted::TABLE).unwrap_err();
    assert_eq!(
        refused(other),
        "answered `describe` with 3, which ABI 1 has no status for"
    );
}

#[test]
fn a_library_that_says_it_is_another_extension_or_needs_another_api_is_refused() {
    let crafted = about("org.example.crafted");
    let other = described(description(&about("org.example.other"), json!([]))).unwrap_err();
    assert_eq!(
        refused(other),
        "says it is `org.example.other` 0.1.0, and its manifest says `org.example.crafted` 0.1.0"
    );
    let later = About::new("org.example.crafted", "Crafted", Version::new(0, 2, 0));
    let later = described(description(&later, json!([]))).unwrap_err();
    assert_eq!(
        refused(later),
        "says it is `org.example.crafted` 0.2.0, and its manifest says `org.example.crafted` 0.1.0"
    );
    let mut newer = description(&crafted, json!([]));
    newer["about"]["extension_api"] = json!("^2");
    let said = refused(described(newer).unwrap_err());
    assert!(
        said.starts_with("is refused: it needs the extension API ^2"),
        "{said}"
    );
}

/// A device provider's descriptor of `kind`, for `role`, as ABI 1 has it: its settings a
/// rate, by a schema the host checks.
pub(super) fn device(kind: &str, role: Role) -> serde_json::Value {
    let schema = json!({ "type": "object", "properties": { "rate": { "type": "number" } } });
    let settings = SettingsSchema::new(1, schema, json!({ "rate": 1.0 })).unwrap();
    let descriptor = DeviceDescriptor::new(kind, role, "A crafted device", settings);
    serde_json::to_value(descriptor.blurb("A device made by hand.")).unwrap()
}

#[test]
fn a_librarys_device_providers_are_checked_as_the_hosts_own_and_registered_as_proxies() {
    let crafted = about("org.example.crafted");
    let with = |devices: serde_json::Value| {
        let mut json = description(&crafted, json!([]));
        json["devices"] = devices;
        described(json)
    };
    let kinds = ["crafted-camera", "crafted-stage", "crafted-light"];
    let roles = [Role::Camera, Role::Stage, Role::Illumination];
    let devices = (kinds.iter().zip(roles)).map(|(kind, role)| device(kind, role));
    let library = with(json!(devices.collect::<Vec<_>>())).unwrap();
    let described: Vec<&str> = library.devices().iter().map(|d| d.kind.as_str()).collect();
    assert_eq!(described, kinds);
    // Checked against the manifest's `provides` by kind, and registered as the host's own.
    let mut provides = Provides::default();
    assert!(
        refused(library.check(&provides).unwrap_err())
            .contains(r#"it registers devices ["crafted-camera", "crafted-light", "crafted-stage"], and its manifest provides []"#)
    );
    provides.devices = kinds.map(str::to_owned).to_vec();
    library.check(&provides).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(&library).unwrap();
    let stage = registrar.devices().get("crafted-stage").unwrap();
    assert_eq!(
        (stage.item.descriptor().role, stage.by.as_str()),
        (Role::Stage, "org.example.crafted")
    );
    assert_eq!(stage.item.settings().schema().defaults["rate"], 1.0);

    // An objective turret, refused by name: ABI 1 takes none (ADR-0037).
    assert_eq!(
        refused(with(json!([device("crafted-turret", Role::Objective)])).unwrap_err()),
        "describes device `crafted-turret`, an objective turret, which this Tetera doesn't take \
         from a library: it takes a camera, a stage or a light"
    );
    // One that isn't a descriptor, one the host refuses, and settings it can't check.
    let said = refused(with(json!([{ "kind": "crafted-x" }])).unwrap_err());
    assert!(
        said.starts_with("describes device `crafted-x`, which isn't one as this Tetera reads it: "),
        "{said}"
    );
    let mut blank = device("crafted-blank", Role::Camera);
    blank["blurb"] = json!(" ");
    assert_eq!(
        refused(with(json!([blank])).unwrap_err()),
        "describes device `crafted-blank`, which the host refuses: blurb: it is empty: say what \
         the device is"
    );
    let mut unchecked = device("crafted-unchecked", Role::Camera);
    unchecked["settings"]["schema"] = json!({ "type": "object", "patternProperties": {} });
    let said = refused(with(json!([unchecked])).unwrap_err());
    assert!(
        said.starts_with("describes device `crafted-unchecked`, which the host refuses: ")
            && said.contains("the settings' schema can't be checked"),
        "{said}"
    );
}

#[test]
fn a_library_that_registers_what_it_cant_carry_is_refused_naming_it_and_every_value_is_carried() {
    let crafted = about("org.example.crafted");
    let refused_node = |node: serde_json::Value| {
        refused(described(description(&crafted, json!([node]))).unwrap_err())
    };
    let said = refused_node(json!({ "id": "crafted.x" }));
    assert!(
        said.starts_with("describes node `crafted.x`, whose descriptor isn't one: "),
        "{said}"
    );
    let said = refused_node(json!({ "summary": 3 }));
    assert!(
        said.starts_with("describes a node, whose descriptor isn't one: "),
        "{said}"
    );
    // A descriptor the pipeline refuses: two inputs of one name.
    let mut twice = scalar_node("crafted.twice");
    twice["inputs"] = json!([twice["inputs"][0], twice["inputs"][0]]);
    let said = refused_node(twice);
    assert!(
        said.starts_with("describes node `crafted.twice` version `1.0.0`, which is refused: "),
        "{said}"
    );
    // Ports of every value the pipeline has on the host, taken both ways (P2.10b).
    let types = [
        json!({ "kind": "raw" }),
        json!({ "kind": "image" }),
        json!({ "kind": "image", "channels": 3, "sample": "f32" }),
        json!({ "kind": "mask" }),
        json!({ "kind": "scalar" }),
        json!({ "kind": "table" }),
        json!({ "kind": "encoded", "format": "jpeg" }),
    ];
    let ports = |side: &str| {
        let port = |(i, ty): (usize, &serde_json::Value)| {
            let mut port =
                json!({ "name": format!("{side}{i}"), "type": ty, "summary": "A value." });
            if side == "out" {
                port["follows"] = json!(format!("in{i}"));
            }
            port
        };
        types.iter().enumerate().map(port).collect::<Vec<_>>()
    };
    let mut every = scalar_node("crafted.every");
    every["inputs"] = json!(ports("in"));
    every["outputs"] = json!(ports("out"));
    let library = described(description(&crafted, json!([every]))).unwrap();
    let carried: Vec<PortType> = library.nodes()[0].inputs.iter().map(|p| p.ty).collect();
    assert_eq!(carried.len(), types.len());
    assert!(carried.iter().all(crate::library::carried));
    // A node for a GPU alone, and one for either, which runs on the CPU.
    let mut gpu = scalar_node("crafted.gpu");
    gpu["backends"] = json!("gpu");
    assert_eq!(
        refused_node(gpu),
        "describes node `crafted.gpu` version `1.0.0`, which runs on a GPU alone: this Tetera \
         runs a library's nodes on the CPU"
    );
    let mut both = scalar_node("crafted.both");
    both["backends"] = json!("both");
    let library = described(description(&crafted, json!([both]))).unwrap();
    assert_eq!(library.nodes()[0].backends, Backends::Cpu);
}
