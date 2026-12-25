//! The values the Thing serves: what came of a package at a start, its manifest's tables, and
//! why a restart is needed, in words. Tetera's reasons to restart, ported from its
//! `crates/tetera-api/src/settings/tests.rs`, with a package refused beside one that fails.

use super::bench::{ID, manifest};
use crate::packages::{AtStart, Does, InPlan, Installed, ManifestView, restart};
use serde_json::json;
use tetera_ext_host::{Guard, Manifest, Outcome, Pending, Planned, Side, State};

/// A side of a pending change: the package at `version`, as `outcome` says.
fn at(version: &str, outcome: Outcome) -> Side {
    Some((version.to_owned(), outcome))
}

fn load(version: &str) -> Side {
    at(version, Outcome::Load)
}

fn pending(id: &str, now: Side, next: Side) -> Pending {
    Pending {
        id: id.to_owned(),
        now,
        next,
    }
}

/// A package of `id` in a plan, at 1.0.0, as `outcome` says.
fn planned(id: &str, outcome: Outcome) -> Planned {
    Planned {
        id: id.to_owned(),
        state: Some(State {
            version: "1.0.0".into(),
            sha256: "ab".repeat(32),
            enabled: true,
            remove: false,
        }),
        manifest: None,
        outcome,
    }
}

#[test]
fn the_reasons_to_restart_say_what_the_next_start_does_and_why() {
    let refused = |by, why: &str| Outcome::Refused {
        by,
        why: why.to_owned(),
    };
    let api = "extension `g`: it needs the extension API ^2, and this Tetera offers 1.0.0";
    let reasons: Vec<_> = [
        pending("a", None, load("1.0.0")),
        pending("b", load("1.0.0"), load("2.0.0")),
        pending("c", load("1.0.0"), at("1.0.0", Outcome::Disabled)),
        pending("d", load("1.0.0"), None),
        pending(
            "e",
            at("1.0.0", Outcome::Disabled),
            at("1.0.0", Outcome::Failed("no library".into())),
        ),
        pending("f", load("1.0.0"), at("1.0.0", Outcome::Removed)),
        // A guard's refusal names the guard; why ends the sentence, its own stop dropped.
        pending("g", None, at("1.0.0", refused(Some(Guard::Api), api))),
        pending(
            "h",
            load("1.0.0"),
            at("1.1.0", refused(None, "it is built for ABI 2.")),
        ),
        pending("i", at("1.0.0", Outcome::Disabled), load("1.0.0")),
    ]
    .iter()
    .map(restart)
    .map(|r| (r.extension, r.why))
    .collect();
    let said = |id: &str, why: String| (id.to_owned(), why);
    assert_eq!(
        reasons,
        [
            said(
                "a",
                "a 1.0.0 is installed: it loads at the next start.".into()
            ),
            said(
                "b",
                "b 2.0.0 replaces 1.0.0: it loads at the next start.".into()
            ),
            said("c", "c is disabled at the next start.".into()),
            said("d", "d is gone at the next start.".into()),
            said("e", "e fails at the next start: no library.".into()),
            said("f", "f is removed at the next start.".into()),
            said(
                "g",
                format!(
                    "g 1.0.0 is installed: it is refused by its api guard at the next start: {api}."
                )
            ),
            said(
                "h",
                "h 1.1.0 replaces 1.0.0: it is refused at the next start: it is built for ABI 2."
                    .into()
            ),
            said("i", "i loads at the next start.".into()),
        ]
    );
}

#[test]
fn a_start_says_what_came_of_each_package_and_why() {
    let cases = [
        (
            Outcome::Load,
            json!({"does": "load", "guard": null, "why": null}),
        ),
        (
            Outcome::Disabled,
            json!({"does": "disabled", "guard": null, "why": null}),
        ),
        (
            Outcome::Removed,
            json!({"does": "removed", "guard": null, "why": null}),
        ),
        (
            Outcome::Refused {
                by: Some(Guard::Platform),
                why: "not a DLL".into(),
            },
            json!({"does": "refused", "guard": "platform", "why": "not a DLL"}),
        ),
        (
            Outcome::Refused {
                by: None,
                why: "built for ABI 2".into(),
            },
            json!({"does": "refused", "guard": null, "why": "built for ABI 2"}),
        ),
        (
            Outcome::Failed("its files are missing".into()),
            json!({"does": "failed", "guard": null, "why": "its files are missing"}),
        ),
    ];
    for (outcome, said) in cases {
        let mut expected = said.clone();
        expected["version"] = json!("1.0.0");
        let start = serde_json::to_value(AtStart::of("1.0.0", &outcome)).unwrap();
        assert_eq!(start, expected, "{outcome:?}");
        // This start's plan says the same, by the package's ID.
        let mut in_plan = expected;
        in_plan["id"] = json!("org.a.one");
        let plan = serde_json::to_value(InPlan::from(&planned("org.a.one", outcome))).unwrap();
        assert_eq!(plan, in_plan);
    }
    // One whose state can't be read has no version, and fails.
    let unread = Planned {
        id: "org.a.two".into(),
        state: None,
        manifest: None,
        outcome: Outcome::Failed("its state can't be read: EOF".into()),
    };
    let plan = InPlan::from(&unread);
    assert_eq!((plan.version.as_str(), plan.does), ("", Does::Failed));
    let installed = serde_json::to_value(Installed::from(&unread)).unwrap();
    assert_eq!(
        installed,
        json!({
            "id": "org.a.two",
            "state": null,
            "manifest": null,
            "next": {
                "version": "", "does": "failed", "guard": null,
                "why": "its state can't be read: EOF",
            },
        })
    );
}

#[test]
fn a_manifest_is_served_as_its_tables() {
    let rust = Manifest::parse(&manifest("1.2.3")).unwrap();
    let served = serde_json::to_value(ManifestView::from(&rust)).unwrap();
    assert_eq!(served["rust"], json!({"library": "lib/invert.dll"}));
    assert_eq!(served["python"], json!(null));
    // The extension API's manifest, as it serialises: its fields as the table names them.
    assert_eq!(
        served["extension"],
        serde_json::to_value(&rust.extension).unwrap()
    );
    let extension = &served["extension"];
    assert_eq!(extension["id"], ID);
    assert_eq!(extension["version"], "1.2.3");
    assert_eq!(extension["publisher"], "Example");
    assert_eq!(extension["extension_api"], "^1.0.0-alpha.2");
    assert_eq!(extension["provides"]["nodes"], json!(["example.invert"]));
    assert_eq!(extension["permissions"], json!(["gpu"]));

    let text = manifest("1.2.3").replace(
        "[rust]\nlibrary = \"lib/invert.dll\"\n",
        "[python]\nentry = \"invert\"\nrequires_python = \">=3.12\"\n",
    );
    let python = Manifest::parse(&text).unwrap();
    let served = serde_json::to_value(ManifestView::from(&python)).unwrap();
    assert_eq!(served["rust"], json!(null));
    assert_eq!(
        served["python"],
        json!({"entry": "invert", "requires_python": ">=3.12"})
    );
}
