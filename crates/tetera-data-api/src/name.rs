//! Names: what a project, a dataset, an artifact and an artifact's part may be called. A
//! project's name is a folder's on disk, an artifact's a file's (P1.07), and a part's a path
//! below its artifact's folder (ADR-0047), so they follow Windows' rules too; a dataset's
//! name is only shown, and its folder is named by its ID.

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

/// The longest name of an artifact's part, in characters (ADR-0047).
pub const MAX_PART_NAME: usize = 255;

/// The most file names in a part's name: its folder's, and those of the folders and the
/// file below it.
pub const MAX_PART_DEPTH: usize = 16;

/// Whether `name` may name a part of an artifact (ADR-0047): a relative path of 2 to
/// [`MAX_PART_DEPTH`] file names joined by `/`, each as [`check_file_name`] says, at most
/// [`MAX_PART_NAME`] characters in all, such as `mosaic_files/12/3_4.jpeg`. Its first file
/// name is its artifact's folder. So it never climbs out of the folder, nor names another
/// place on Windows: no `..`, no `\`, no drive.
pub fn check_part_name(name: &str) -> Result<()> {
    let length = name.chars().count();
    if length > MAX_PART_NAME {
        return Err(Error::invalid_argument(format!(
            "a part's name is at most {MAX_PART_NAME} characters, and {:?}… is {length}",
            name.chars().take(32).collect::<String>()
        )));
    }
    let depth = name.split('/').count();
    if !(2..=MAX_PART_DEPTH).contains(&depth) {
        return Err(Error::invalid_argument(format!(
            "a part's name, {name:?}, is 2 to {MAX_PART_DEPTH} file names joined by `/`, its \
             artifact's folder first, such as `mosaic_files/12/3_4.jpeg`"
        )));
    }
    for file in name.split('/') {
        check_file_name("a file", file)
            .map_err(|e| Error::invalid_argument(format!("part {name:?}: {}", e.message())))?;
    }
    Ok(())
}

/// Whether `a` and `b` would name the same folder on Windows, which ignores case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.chars().map(fold).eq(b.chars().map(fold))
}

/// `name` as Windows compares names, case ignored: two names are the same folder's if their
/// folds are equal, as [`same_name`] says.
pub(crate) fn folded(name: &str) -> String {
    name.chars().map(fold).collect()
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

    #[test]
    fn a_part_is_named_by_a_path_of_file_names_in_its_folder() {
        let longest = ['a', 'b', 'c', 'd']
            .map(|c| c.to_string().repeat(63))
            .join("/");
        assert_eq!(longest.chars().count(), MAX_PART_NAME, "{longest}");
        let deepest = ["d"; MAX_PART_DEPTH].join("/");
        for good in [
            "mosaic_files/12/3_4.jpeg",
            "mosaic_files/0/0_0.jpeg",
            "a.zarr/zarr.json",
            "Mosaik ä/x",
            longest.as_str(),
            deepest.as_str(),
        ] {
            assert!(check_part_name(good).is_ok(), "{good:?}");
        }
        let too_long = format!("{longest}b");
        let too_deep = format!("{deepest}/d");
        for bad in [
            "",
            "mosaic.dzi",
            "/x/y.jpeg",
            "x/y/",
            "x//y",
            "x/../y",
            "../x",
            "x/./y",
            "x/.parts.jsonl",
            "x\\y/z",
            "x/y\\z",
            "C:/x",
            "x/CON",
            "x/nul.jpeg",
            "x/ y",
            "x/y ",
            "x/y:z",
            "x/y\tz",
            too_long.as_str(),
            too_deep.as_str(),
        ] {
            let refused = check_part_name(bad).expect_err(bad);
            assert_eq!(refused.kind(), tetera_core::ErrorKind::InvalidArgument);
            assert!(refused.message().contains("part"), "{refused}");
        }
    }

    #[test]
    fn a_fold_is_the_same_for_the_same_folder() {
        assert_eq!(folded("Mosaic_Files/Ä"), folded("MOSAIC_files/ä"));
        assert_ne!(folded("Straße"), folded("STRASSE"));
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
