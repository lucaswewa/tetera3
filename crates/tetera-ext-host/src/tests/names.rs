//! Names as Windows reads them: checked, folded and placed.

use crate::Guard;
use crate::names::{MAX_PART, check, check_id, fold, local};
use proptest::prelude::*;
use std::path::Path;
use tetera_ext_api::data::name::same_name;

#[test]
fn a_name_is_read_with_its_backslashes_as_slashes() {
    assert_eq!(check("lib/invert.dll").unwrap(), "lib/invert.dll");
    assert_eq!(check("lib\\invert.dll").unwrap(), "lib/invert.dll");
    assert_eq!(check("a\\b/c\\d.txt").unwrap(), "a/b/c/d.txt");
    assert_eq!(check(".gitignore").unwrap(), ".gitignore");
    assert_eq!(check("__init__.py").unwrap(), "__init__.py");
}

#[test]
fn a_refusal_names_the_name_as_it_was_written() {
    let refusal = check("lib\\..\\x").unwrap_err();
    assert_eq!(refusal.guard, Guard::Traversal);
    assert_eq!(
        refusal.reason,
        "`lib\\..\\x` climbs out of the package with `..`"
    );
}

#[test]
fn a_part_is_at_most_255_utf_16_units() {
    assert!(check(&"x".repeat(MAX_PART)).is_ok());
    assert_eq!(
        check(&"x".repeat(MAX_PART + 1)).unwrap_err().guard,
        Guard::Name
    );
    // Beyond the basic plane, a character is two units.
    let wide = "😀".repeat(128);
    assert_eq!(wide.encode_utf16().count(), 256);
    assert_eq!(check(&wide).unwrap_err().guard, Guard::Name);
    assert!(check(&"é".repeat(MAX_PART)).is_ok());
}

#[test]
fn an_id_is_a_folders_name_too() {
    assert!(check_id("org.example.invert").is_ok());
    assert!(check_id("console.x").is_ok());
    let refusal = check_id("con.example.x").unwrap_err();
    assert_eq!(refusal.guard, Guard::Reserved);
    assert!(
        refusal
            .reason
            .contains("begins with `con`, a name Windows keeps for a device"),
        "{refusal}"
    );
}

#[test]
fn a_name_is_folded_as_windows_folds_it() {
    assert_eq!(fold("readme.md"), "README.MD");
    assert_eq!(
        fold("Straße"),
        "STRAßE",
        "ß has no one character in upper case"
    );
    assert_eq!(fold("ǆ"), "Ǆ");
    assert_eq!(fold("ÉCOLE.txt"), fold("école.TXT"));
}

#[test]
fn a_name_is_placed_with_windows_separators() {
    let root = Path::new(r"C:\ProgramData\Tetera\extensions\org.example.invert\1.2.3");
    assert_eq!(
        local(root, "lib/invert.dll"),
        Path::new(r"C:\ProgramData\Tetera\extensions\org.example.invert\1.2.3\lib\invert.dll")
    );
    assert!(!local(root, "a/b/c").to_string_lossy().contains('/'));
}

proptest! {
    /// Two names are the same, folded, exactly when `tetera-data-api` says they would name
    /// the same folder on Windows.
    #[test]
    fn folding_agrees_with_the_data_apis_same_name(a in "\\PC{0,8}", b in "\\PC{0,8}") {
        prop_assert_eq!(fold(&a) == fold(&b), same_name(&a, &b));
    }

    /// Whatever a name, a name checked has no backslash, no empty or `.` or `..` part, and
    /// placed in a folder, stays in it.
    #[test]
    fn a_name_checked_stays_in_its_folder(name in "[a-zA-Z0-9 ._/\\\\:<>|?*-]{0,24}") {
        if let Ok(checked) = check(&name) {
            prop_assert!(!checked.contains('\\'));
            for part in checked.split('/') {
                prop_assert!(!part.is_empty() && part != "." && part != "..");
                prop_assert!(!part.ends_with(['.', ' ']));
            }
            let root = Path::new(r"C:\data\x");
            prop_assert!(local(root, &checked).starts_with(root));
        }
    }
}
