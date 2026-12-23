//! Names: what a project, a dataset and an artifact may be called. A project's name is a
//! folder's on disk and an artifact's a file's (P1.07), so both follow Windows' rules too;
//! a dataset's name is only shown, and its folder is named by its ID.

use tetera_core::{Error, Result};

/// The longest name, in characters.
pub const MAX_NAME: usize = 64;

/// The names Windows keeps for devices, which no file or folder may take, with or without an
/// extension, as Microsoft's "Naming Files, Paths, and Namespaces" lists them. Since the
/// extension API's 1.0.0-alpha.2 they include `COM0` and `LPT0`, and `COM` and `LPT` with a
/// superscript 1, 2 or 3, which only this list keeps out: `char::is_alphanumeric` takes a
/// superscript digit.
const RESERVED: [&str; 30] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// Whether `name` may name a dataset: 1 to [`MAX_NAME`] characters, no control characters,
/// and not beginning or ending with a space.
pub fn check_dataset_name(name: &str) -> Result<()> {
    check_shown("a dataset", name)
}

/// Whether `name` may name `what`, a project or an artifact, whose name is a folder's or a
/// file's: as [`check_dataset_name`] says, made only of letters, digits, spaces, dots, dashes
/// and underscores, neither beginning nor ending with a dot, and not a name Windows keeps for
/// a device (`CON`, `NUL`, `COM1` and the like), with or without an extension.
pub fn check_file_name(what: &str, name: &str) -> Result<()> {
    check_shown(what, name)?;
    let allowed = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_');
    if let Some(c) = name.chars().find(|&c| !allowed(c)) {
        return Err(Error::invalid_argument(format!(
            "{what}'s name, {name:?}, can't hold {c:?}: only letters, digits, spaces, dots, dashes and underscores"
        )));
    }
    if name.starts_with('.') || name.ends_with('.') {
        return Err(Error::invalid_argument(format!(
            "{what}'s name, {name:?}, can't begin or end with a dot"
        )));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err(Error::invalid_argument(format!(
            "{what}'s name, {name:?}, is one Windows keeps for a device"
        )));
    }
    Ok(())
}

/// Whether `a` and `b` would name the same folder on Windows, which ignores case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.chars().map(fold).eq(b.chars().map(fold))
}

/// `c` in upper case, where that is one character, as Windows compares names.
fn fold(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

fn check_shown(what: &str, name: &str) -> Result<()> {
    let length = name.chars().count();
    let fine = (1..=MAX_NAME).contains(&length)
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.chars().any(char::is_control);
    if fine {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "{what}'s name, {name:?}: 1 to {MAX_NAME} characters, no control characters, beginning and ending with neither a space"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_dataset_may_be_called_almost_anything() {
        for good in ["Slide 3", "Kidney, H&E (20×)", "x", &"a".repeat(MAX_NAME)] {
            assert!(check_dataset_name(good).is_ok(), "{good:?}");
        }
        for bad in [
            "",
            " lead",
            "trail ",
            "tab\there",
            &"a".repeat(MAX_NAME + 1),
        ] {
            assert!(check_dataset_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_project_or_an_artifact_is_named_as_windows_allows() {
        for good in [
            "Slides",
            "run_2026-12-22",
            "thumbnail.jpg",
            "Probe 1.2",
            "Gewebe ä",
        ] {
            assert!(check_file_name("a project", good).is_ok(), "{good:?}");
        }
        let bad = [
            "a/b",
            "a\\b",
            "a:b",
            "what?",
            "star*",
            "<x>",
            "pipe|",
            "quote\"",
            ".hidden",
            "trailing.",
            "CON",
            "con",
            "nul.txt",
            "COM1",
            "Lpt9.tar.gz",
            "AUX .txt",
            "",
        ];
        for name in bad {
            let refused = check_file_name("a project", name).unwrap_err();
            assert!(
                refused.to_string().contains("a project's name"),
                "{refused}"
            );
        }
        assert!(
            check_file_name("a project", "CONSOLE").is_ok(),
            "only the name itself"
        );
    }

    #[test]
    fn the_device_names_newer_windows_keeps_are_refused_too() {
        for name in [
            "COM0",
            "lpt0",
            "COM¹",
            "com².txt",
            "LPT³ .csv",
            "Lpt¹.tar.gz",
        ] {
            let refused = check_file_name("an artifact", name)
                .err()
                .unwrap_or_else(|| panic!("{name:?}, a device's name, was taken"));
            assert!(
                refused.to_string().contains("keeps for a device"),
                "{name}: {refused}"
            );
        }
        // Only those: a superscript 4 is no device's, nor is a superscript beside more.
        for name in ["COM10", "COM0x", "LPT", "COM¹0", "c¹", "LPT⁴"] {
            assert!(check_file_name("an artifact", name).is_ok(), "{name}");
        }
    }

    #[test]
    fn names_differing_in_case_are_the_same_folder() {
        assert!(same_name("Slides", "SLIDES"));
        assert!(same_name("Gewebe ä", "GEWEBE Ä"));
        assert!(!same_name("Slides", "Slide"));
        assert!(!same_name("Straße", "STRASSE"), "Windows doesn't expand ß");
    }

    proptest! {
        #[test]
        fn every_file_name_is_a_dataset_name(name in "[A-Za-z0-9 ._-]{1,64}") {
            if check_file_name("a file", &name).is_ok() {
                prop_assert!(check_dataset_name(&name).is_ok());
            }
            prop_assert!(same_name(&name, &name.to_lowercase()));
        }
    }
}
