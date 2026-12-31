//! The manifest: its tables, every field, the unknown one, and the extension API's range.

use super::{MANIFEST, PYTHON, python, with};
use crate::{Code, Guard, Kind, Manifest, Refusal};
use tetera_ext_api::semver::{Version, VersionReq};
use tetera_ext_api::{About, Permission, version};

fn refused(text: &str) -> Refusal {
    match Manifest::parse(text) {
        Ok(manifest) => panic!("a manifest was taken: {manifest:?}"),
        Err(refusal) => refusal,
    }
}

fn refused_by(text: &str, guard: Guard, words: &str) {
    let refusal = refused(text);
    assert_eq!(refusal.guard, guard, "{refusal}");
    assert!(
        refusal.reason.contains(words),
        "`{refusal}` doesn't say `{words}`"
    );
}

/// The manifest with its range replaced by `range`.
fn ranged(range: &str) -> String {
    with("\"^1.0\"", &format!("\"{range}\""))
}

#[test]
fn every_field_of_a_manifest_is_read() {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let extension = &manifest.extension;
    assert_eq!(manifest.id(), "org.example.invert");
    assert_eq!(extension.name, "Invert");
    assert_eq!(extension.publisher, "Example");
    assert_eq!(manifest.version(), &Version::new(1, 2, 3));
    assert_eq!(extension.license, "MIT OR Apache-2.0");
    assert_eq!(extension.description, "Inverts an image's samples.");
    assert_eq!(manifest.extension_api().to_string(), "^1.0");
    assert_eq!(extension.provides.nodes, ["example.invert"]);
    assert!(extension.provides.workflows.is_empty() && extension.provides.panels.is_empty());
    assert_eq!(extension.permissions, [Permission::Gpu]);
    assert_eq!(
        manifest.code,
        Code::Rust {
            library: "lib/invert.dll".into()
        }
    );
    assert_eq!(manifest.code.kind(), Kind::Rust);
    assert_eq!(manifest.code.kind().name(), "rust");
    assert_eq!(manifest.code.paths(), ["lib/invert.dll"]);
    assert_eq!(
        manifest.about(),
        About::new("org.example.invert", "Invert", Version::new(1, 2, 3))
            .needs(VersionReq::parse("^1.0").unwrap())
    );
}

#[test]
fn a_python_manifest_names_its_module_and_needs_its_environment() {
    let text = python()
        .replace(
            "permissions = [\"gpu\"]",
            "permissions = [\"instrument\", \"gpu\"]",
        )
        .replace(
            "nodes = [\"example.invert\"]",
            "nodes = [\"example.invert\"]\nworkflows = [\"sweep\"]\npanels = [\"example.panel\"]",
        );
    let manifest = Manifest::parse(&text).unwrap();
    assert_eq!(
        manifest.code,
        Code::Python {
            entry: "invert".into(),
            requires_python: ">=3.12".into()
        }
    );
    assert_eq!(manifest.code.kind(), Kind::Python);
    assert_eq!(manifest.code.kind().name(), "python");
    assert_eq!(manifest.code.paths(), ["pyproject.toml", "uv.lock"]);
    assert_eq!(manifest.extension.provides.workflows, ["sweep"]);
    assert_eq!(manifest.extension.provides.panels, ["example.panel"]);
    assert_eq!(
        manifest.extension.permissions,
        [Permission::Instrument, Permission::Gpu]
    );
}

#[test]
fn an_unknown_field_or_table_is_refused_by_its_name_wherever_it_is() {
    for (from, to, name) in [
        (
            "permissions = ",
            "homepage = \"https://example.org\"\npermissions = ",
            "homepage",
        ),
        ("nodes = ", "filters = [\"x.y\"]\nnodes = ", "filters"),
        ("library = ", "abi = 2\nlibrary = ", "abi"),
        ("[rust]", "[docs]\nurl = \"x\"\n\n[rust]", "docs"),
        ("permissions = ", "kind = \"rust\"\npermissions = ", "kind"),
    ] {
        refused_by(&with(from, to), Guard::Manifest, name);
    }
    refused_by(
        &MANIFEST.replace("[rust]", "[go]"),
        Guard::Manifest,
        "unknown field `go`",
    );
}

#[test]
fn the_extension_api_range_is_checked_against_this_one() {
    // A 1.0 extension's ranges, and a 1.1's.
    for range in [
        "^1.0",
        "^1",
        "^1.0.0",
        "^1.1",
        "~1.1",
        ">=1.0.0, <2",
        "=1.1.0",
    ] {
        assert!(Manifest::parse(&ranged(range)).is_ok(), "{range}");
    }
    // An extension that needs a later API is refused by an earlier Tetera, which says why.
    let text = ranged("^1.2");
    refused_by(
        &text,
        Guard::Api,
        &format!(
            "extension `org.example.invert`: it needs the extension API ^1.2, and this Tetera \
             offers {}",
            version::API
        ),
    );
    assert!(Manifest::parse_for(&text, &Version::new(1, 6, 0)).is_ok());
}

#[test]
fn an_extension_built_for_the_alpha_is_refused_naming_both_versions() {
    for range in [
        "^1.0.0-alpha.2",
        "^1.0.0-alpha.1",
        "^1.0.0-alpha",
        ">=1.0.0-alpha.1, <2",
    ] {
        refused_by(
            &ranged(range),
            Guard::Api,
            &format!(
                "extension `org.example.invert`: it needs the extension API {}, and this \
                 Tetera offers 1.1.0: it is built for a prerelease, and must be built again \
                 for ^1.1",
                VersionReq::parse(range).unwrap()
            ),
        );
    }
    refused_by(
        &ranged("=1.0.0-alpha.2"),
        Guard::Api,
        "it needs the extension API =1.0.0-alpha.2, and this Tetera offers 1.1.0",
    );
    // The alpha took its own ranges, and a later alpha's.
    let alpha = Version::parse("1.0.0-alpha.2").unwrap();
    assert!(Manifest::parse_for(&ranged("^1.0.0-alpha.1"), &alpha).is_ok());
}

#[test]
fn a_newer_manifest_is_refused_by_its_range_not_by_its_new_fields() {
    let text = ranged("^2").replace("permissions = ", "sandbox = true\npermissions = ")
        + "\n[gpu]\nx = 1\n";
    refused_by(
        &text,
        Guard::Api,
        &format!(
            "needs the extension API ^2, and this Tetera offers {}",
            version::API
        ),
    );
    // Under the API it was written for, its new field is the one refused, by name.
    let refusal = Manifest::parse_for(&text, &Version::new(2, 0, 0)).unwrap_err();
    assert_eq!(refusal.guard, Guard::Manifest, "{refusal}");
    assert!(refusal.reason.contains("sandbox"), "{refusal}");
}

#[test]
fn the_range_must_be_given_as_a_range() {
    refused_by(
        &with("extension_api = \"^1.0\"\n", ""),
        Guard::Manifest,
        "names no `extension_api`",
    );
    refused_by(
        &with("\"^1.0\"", "1"),
        Guard::Manifest,
        "as other than text",
    );
    refused_by(
        &ranged("one"),
        Guard::Manifest,
        "`one`, which isn't a range",
    );
    refused_by("id = \"x\n", Guard::Manifest, "isn't TOML, at line 1");
    refused_by(
        "[extension]\nid = \"x\"\n\n[rust\n",
        Guard::Manifest,
        "isn't TOML, at line 4",
    );
    refused_by("", Guard::Manifest, "has no `[extension]` table");
    refused_by(
        "extension = 3\n",
        Guard::Manifest,
        "has no `[extension]` table",
    );
}

#[test]
fn a_manifests_error_names_its_line() {
    refused_by(
        &with("permissions = ", "homepage = \"x\"\npermissions = "),
        Guard::Manifest,
        "at line 9",
    );
    refused_by(
        &with("\"1.2.3\"", "\"1.2\""),
        Guard::Manifest,
        "the manifest is wrong, at line 5",
    );
}

#[test]
fn an_id_is_reverse_dns_in_lower_case() {
    for id in ["com.example.x", "org.a-b.c1", "io.x9"] {
        let text = with("org.example.invert", id);
        assert_eq!(Manifest::parse(&text).unwrap().id(), id);
    }
    let long = format!("org.{}", "x".repeat(97));
    for id in [
        "Org.example.invert",
        "invert",
        "org..invert",
        "org.-x",
        "org.x-",
        "org.ex_ample",
        "org.example.",
        long.as_str(),
    ] {
        let refusal = refused(&with("\"org.example.invert\"", &format!("\"{id}\"")));
        assert_eq!(refusal.guard, Guard::Manifest, "{id}");
        assert!(refusal.reason.contains("id: "), "{id}: {refusal}");
    }
    let refusal = refused(&with("\"org.example.invert\"", &format!("\"{long}\"")));
    assert!(
        refusal.reason.contains("at most 100 characters"),
        "{refusal}"
    );
    let longest = format!("org.{}.{}", "x".repeat(63), "y".repeat(32));
    assert_eq!(longest.len(), 100);
    let text = with("org.example.invert", &longest);
    assert_eq!(Manifest::parse(&text).unwrap().id(), longest);
}

#[test]
fn an_id_whose_first_label_windows_keeps_for_a_device_is_refused() {
    for id in ["con.example.x", "nul.x", "com1.example", "lpt9.a", "aux.b"] {
        refused_by(
            &with("org.example.invert", id),
            Guard::Reserved,
            &format!("the extension's ID, `{id}`, begins with"),
        );
    }
    for id in ["console.example", "example.con", "com10.x"] {
        assert!(
            Manifest::parse(&with("org.example.invert", id)).is_ok(),
            "{id}"
        );
    }
}

#[test]
fn a_version_is_semver_and_short_enough_for_a_folder() {
    refused_by(
        &with("\"1.2.3\"", "\"1.2\""),
        Guard::Manifest,
        "the manifest",
    );
    let long = format!("1.2.3-{}", "a".repeat(250));
    refused_by(
        &with("\"1.2.3\"", &format!("\"{long}\"")),
        Guard::Manifest,
        "a version of 256 characters, more than Windows' 255",
    );
    let longest = format!("1.2.3-{}", "a".repeat(249));
    let manifest = Manifest::parse(&with("\"1.2.3\"", &format!("\"{longest}\""))).unwrap();
    assert_eq!(manifest.version().to_string(), longest);
}

#[test]
fn the_words_for_people_are_given() {
    for field in ["name", "publisher", "license", "description"] {
        let line = MANIFEST
            .lines()
            .find(|l| l.starts_with(&format!("{field} =")))
            .unwrap();
        refused_by(
            &with(line, &format!("{field} = \"  \"")),
            Guard::Manifest,
            &format!("{field}: it is empty"),
        );
    }
    refused_by(
        &with("name = \"Invert\"\n", ""),
        Guard::Manifest,
        "missing field `name`",
    );
}

#[test]
fn what_it_provides_is_checked_as_the_api_checks_it() {
    refused_by(
        &with("nodes = [\"example.invert\"]", "nodes = []"),
        Guard::Manifest,
        "provides: nothing",
    );
    refused_by(
        &with("[extension.provides]\nnodes = [\"example.invert\"]\n", ""),
        Guard::Manifest,
        "provides: nothing",
    );
    refused_by(
        &with(
            "\"example.invert\"]",
            "\"example.invert\", \"example.invert\"]",
        ),
        Guard::Manifest,
        "provides: the node `example.invert` twice",
    );
    refused_by(
        &with("nodes = [\"example.invert\"]", "devices = [\"Sim Camera\"]"),
        Guard::Manifest,
        "provides: ",
    );
    // Every problem is named at once.
    let refusal =
        refused(&with("name = \"Invert\"", "name = \"\"").replace("[\"example.invert\"]", "[]"));
    assert!(refusal.reason.contains("has 2 problems"), "{refusal}");
}

#[test]
fn permissions_are_known_and_each_named_once() {
    let text = with("permissions = [\"gpu\"]\n", "");
    assert!(
        Manifest::parse(&text)
            .unwrap()
            .extension
            .permissions
            .is_empty()
    );
    refused_by(
        &with("[\"gpu\"]", "[\"gpu\", \"gpu\"]"),
        Guard::Manifest,
        "permissions: `gpu` is named twice",
    );
    refused_by(
        &with("[\"gpu\"]", "[\"network\"]"),
        Guard::Manifest,
        "network",
    );
}

#[test]
fn its_code_is_one_table_and_only_one() {
    refused_by(
        &with("[rust]\nlibrary = \"lib/invert.dll\"\n", ""),
        Guard::Manifest,
        "names no code: a `[rust]` or a `[python]` table",
    );
    refused_by(
        &format!("{MANIFEST}\n{PYTHON}"),
        Guard::Manifest,
        "has both a `[rust]` and a `[python]` table",
    );
}

#[test]
fn a_library_is_a_dll_inside_the_package() {
    let library = |path: &str| with("lib/invert.dll", path);
    for (path, read) in [
        ("lib/invert.DLL", "lib/invert.DLL"),
        ("lib\\invert.dll", "lib/invert.dll"),
        ("invert.dll", "invert.dll"),
        ("bin/x64/my invert.dll", "bin/x64/my invert.dll"),
    ] {
        let text = library(&path.replace('\\', "\\\\"));
        let manifest = Manifest::parse(&text).unwrap_or_else(|r| panic!("{path}: {r}"));
        assert_eq!(manifest.code.paths(), [read]);
    }
    for path in [
        "lib/invert.so",
        "lib/libinvert.dylib",
        "lib/.dll",
        "lib/dll",
        "lib/x.dll.txt",
    ] {
        refused_by(&library(path), Guard::Manifest, "which isn't a `.dll`");
    }
    for (path, guard, why) in [
        (
            "../invert.dll",
            Guard::Traversal,
            "the manifest's library: `../invert.dll` climbs out",
        ),
        ("/lib/invert.dll", Guard::Traversal, "is an absolute path"),
        ("C:/lib/invert.dll", Guard::Traversal, "names a drive"),
        (
            "lib/con.dll",
            Guard::Reserved,
            "a name Windows keeps for a device",
        ),
        (
            "lib./invert.dll",
            Guard::Reserved,
            "ending in a dot or a space",
        ),
        ("lib//invert.dll", Guard::Name, "has an empty part"),
    ] {
        refused_by(&library(path), guard, why);
    }
}

#[test]
fn a_python_entry_is_a_module_and_its_versions_are_given() {
    let python = |requires: &str, entry: &str| {
        with(
            "[rust]\nlibrary = \"lib/invert.dll\"\n",
            &format!("[python]\nentry = \"{entry}\"\nrequires_python = \"{requires}\"\n"),
        )
    };
    for entry in ["invert", "_x.y2", "a.b.c"] {
        assert!(Manifest::parse(&python(">=3.12", entry)).is_ok(), "{entry}");
    }
    for entry in ["1x", "a..b", "a-b", "", "a.", "café"] {
        refused_by(
            &python(">=3.12", entry),
            Guard::Manifest,
            "which isn't a module's dotted name",
        );
    }
    refused_by(
        &python(" ", "invert"),
        Guard::Manifest,
        "gives `requires_python` empty",
    );
    refused_by(
        &with(
            "[rust]\nlibrary = \"lib/invert.dll\"\n",
            "[python]\nentry = \"invert\"\n",
        ),
        Guard::Manifest,
        "missing field `requires_python`",
    );
}
