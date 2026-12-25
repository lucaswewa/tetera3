//! What Windows' own tools pack: the same folder, a manifest, a library, a guide and a README,
//! packed on the laptop by Windows PowerShell 5.1's `Compress-Archive` (its Archive module
//! 1.0.1.0) and by Windows' `tar.exe` (bsdtar 3.8.9), as `docs/notes/P2.09.md` says.
//!
//! `Compress-Archive` names its entries with backslashes, makes no folders' entries, and says
//! no attributes; `tar.exe` names them with `/`, makes the folders' entries, gives Unix modes,
//! and puts each file's sizes and checksum in a data descriptor after its data.

use super::installed::{ID, install, names, root};
use super::{MANIFEST, Scratch, library};
use crate::installed::STATE;
use crate::{Extensions, Package};
use std::fs;
use std::io::Cursor;

/// `Compress-Archive -Path src\* -DestinationPath compress-archive.zip`.
const COMPRESS_ARCHIVE: &[u8] = include_bytes!("fixtures/compress-archive.zip");

/// `tar.exe -a -c -f tar.zip -C src manifest.toml lib docs README.md`.
const TAR: &[u8] = include_bytes!("fixtures/tar.zip");

fn contains(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

#[test]
fn what_compress_archive_packs_is_read_with_its_backslashes_as_slashes() {
    assert!(contains(COMPRESS_ARCHIVE, b"lib\\invert.dll"));
    let package = Package::read(Cursor::new(COMPRESS_ARCHIVE)).unwrap();
    let names: Vec<_> = package.entries().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "docs/guide.md",
            "lib/invert.dll",
            "manifest.toml",
            "README.md"
        ]
    );
    assert_eq!(package.manifest().id(), ID);
}

#[test]
fn what_tar_packs_is_read_with_its_folders_and_data_descriptors() {
    assert!(contains(TAR, b"lib/invert.dll"));
    let package = Package::read(Cursor::new(TAR)).unwrap();
    let entries: Vec<_> = (package.entries().iter())
        .map(|e| (e.name.as_str(), e.folder))
        .collect();
    assert_eq!(
        entries,
        [
            ("manifest.toml", false),
            ("lib", true),
            ("lib/invert.dll", false),
            ("docs", true),
            ("docs/guide.md", false),
            ("README.md", false),
        ]
    );
}

#[test]
fn what_either_packs_installs_as_the_same_files() {
    for (bytes, readme) in [(COMPRESS_ARCHIVE, "README.md"), (TAR, "README.md")] {
        let scratch = Scratch::new();
        let root = root(&scratch);
        let extensions = Extensions::open(&root).unwrap();
        let done = install(&extensions, bytes.to_vec());
        assert_eq!((done.id.as_str(), done.version.as_str()), (ID, "1.2.3"));
        let version = root.join(ID).join("1.2.3");
        assert_eq!(names(&root.join(ID)), ["1.2.3", STATE]);
        assert_eq!(
            names(&version),
            ["README.md", "docs", "lib", "manifest.toml"]
        );
        assert_eq!(
            fs::read_to_string(version.join("manifest.toml")).unwrap(),
            MANIFEST
        );
        assert_eq!(
            fs::read(version.join("lib").join("invert.dll")).unwrap(),
            library()
        );
        assert_eq!(
            fs::read(version.join("docs").join("guide.md")).unwrap(),
            b"# Invert\n\nIt inverts.\n"
        );
        assert_eq!(fs::read(version.join(readme)).unwrap(), b"# Invert\n");
    }
}
