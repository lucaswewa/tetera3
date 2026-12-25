//! A name in a package, as Windows will read it (ADR-0028): a path relative to the package's
//! folder, in plain parts, with none that Windows keeps for itself, drops, or reads as another
//! (Microsoft's "Naming Files, Paths, and Namespaces").
//!
//! A backslash is read as `/`, as Windows reads it, so that what Windows PowerShell 5.1's
//! `Compress-Archive` packs is read, and every rule then holds for the name as read.

use crate::refusal::{Guard, Refusal};
use std::path::{Path, PathBuf};

/// The longest part of a name Windows makes, in UTF-16 code units.
pub const MAX_PART: usize = 255;

/// The names Windows keeps for devices, in any case, with or without an extension: those
/// Microsoft lists, as `tetera-data-api`'s names keep out, and the console's own two.
const DEVICES: [&str; 32] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³", "CONIN$", "CONOUT$",
];

/// The characters Windows keeps, beside the separators and the control characters.
const KEPT: [char; 7] = ['<', '>', ':', '"', '|', '?', '*'];

/// `raw`, an entry's name without a folder's trailing `/`, or a path a manifest gives, as
/// Windows will read it: its backslashes as `/`, relative and inside the package, each part
/// plain and one Windows makes as it is named. Refused by the [`Guard`] it breaks, naming
/// `raw` as it was written:
///
/// - [`Guard::Traversal`]: a `..` part, an absolute path, or a drive;
/// - [`Guard::Name`]: empty, a control character, an empty or `.` part, or a part longer
///   than [`MAX_PART`];
/// - [`Guard::Reserved`]: a part with a character Windows keeps, one ending in a dot or a
///   space, or a device's name, such as `NUL.txt`.
pub(crate) fn check(raw: &str) -> Result<String, Refusal> {
    let refuse = |guard, why: &str| Err(Refusal::new(guard, format!("`{raw}` {why}")));
    if raw.is_empty() {
        return Err(Refusal::new(Guard::Name, "an entry has an empty name"));
    }
    if raw.chars().any(char::is_control) {
        return Err(Refusal::new(
            Guard::Name,
            format!("{raw:?} has a control character"),
        ));
    }
    let name = raw.replace('\\', "/");
    if name.starts_with('/') {
        return refuse(Guard::Traversal, "is an absolute path");
    }
    if let [letter, b':', ..] = name.as_bytes()
        && letter.is_ascii_alphabetic()
    {
        return refuse(Guard::Traversal, "names a drive");
    }
    if name.split('/').any(|part| part == "..") {
        return refuse(Guard::Traversal, "climbs out of the package with `..`");
    }
    for part in name.split('/') {
        match part {
            "." => return refuse(Guard::Name, "has a `.` part"),
            "" => return refuse(Guard::Name, "has an empty part"),
            _ => {}
        }
        let length = part.encode_utf16().count();
        if length > MAX_PART {
            let why = format!("has a part of {length} characters, more than Windows' {MAX_PART}");
            return refuse(Guard::Name, &why);
        }
        if let Some(c) = part.chars().find(|c| KEPT.contains(c)) {
            let why = match c {
                ':' => "has a `:`, which Windows keeps for drives and streams".to_owned(),
                c => format!("has `{c}`, which Windows keeps"),
            };
            return refuse(Guard::Reserved, &why);
        }
        if part.ends_with(['.', ' ']) {
            let why = "has a part ending in a dot or a space, which Windows drops";
            return refuse(Guard::Reserved, why);
        }
        if device(part) {
            let why = format!("has `{part}`, a name Windows keeps for a device");
            return refuse(Guard::Reserved, &why);
        }
    }
    Ok(name)
}

/// Whether `part` is a name Windows keeps for a device: its stem, before its first dot and
/// without the spaces that end it, is one of [`DEVICES`], in any case.
fn device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    DEVICES.iter().any(|d| d.eq_ignore_ascii_case(stem))
}

/// Whether the extension `id` may name its folder on Windows: its first label, the stem
/// Windows reads a device's name from, isn't one. [`Guard::Reserved`] if it is.
pub(crate) fn check_id(id: &str) -> Result<(), Refusal> {
    if device(id) {
        let first = id.split('.').next().unwrap_or(id);
        return Err(Refusal::new(
            Guard::Reserved,
            format!(
                "the extension's ID, `{id}`, begins with `{first}`, a name Windows keeps for a \
                 device, so its folder can't be made"
            ),
        ));
    }
    Ok(())
}

/// `name` folded as Windows compares names: each character in upper case, where that is one
/// character, as `tetera-data-api`'s `same_name` folds them. Two names the same when folded
/// are the same file or folder on Windows.
pub(crate) fn fold(name: &str) -> String {
    name.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// Where the checked `name` is, in the folder `root`: each of its parts pushed in turn, so
/// that the path has Windows' own separators, as its loader asks.
pub(crate) fn local(root: &Path, name: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in name.split('/') {
        path.push(part);
    }
    path
}
