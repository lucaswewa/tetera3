//! The reader: a sound package, then each guard on its own hostile package.

use super::raw::{self, Raw};
use super::{MANIFEST, PYTHON, good, hostile, library, python, refused, sound, with};
use crate::package::copy_exactly;
use crate::{Code, Entry, Guard, Limits, Package, Refusal, Writer};
use std::io::Cursor;
use tetera_ext_api::core::{Error, ErrorKind, digest};

pub(super) fn refused_by(bytes: Vec<u8>, guard: Guard, words: &str) {
    let refusal = refused(bytes);
    assert_eq!(refusal.guard, guard, "{refusal}");
    assert!(
        refusal.reason.contains(words),
        "`{refusal}` doesn't say `{words}`"
    );
}

/// A package of the sound manifest and `library` as its library.
fn with_library(library: &[u8]) -> Vec<u8> {
    raw::zip(&[
        Raw::stored("manifest.toml", MANIFEST.as_bytes()),
        Raw::deflated("lib/invert.dll", library),
    ])
}

#[test]
fn a_package_is_read_with_its_manifest_its_entries_and_its_sha_256() {
    let bytes = good();
    let package = Package::read(Cursor::new(bytes.clone())).unwrap();
    assert_eq!(package.manifest().id(), "org.example.invert");
    let names: Vec<_> = package.entries().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["manifest.toml", "lib/invert.dll", "README.md"]);
    assert!(package.entries().iter().all(|e| !e.folder));
    assert_eq!(package.unpacked(), (MANIFEST.len() + 4_096 + 9) as u64);
    assert_eq!(package.sha256(), digest::sha256(&bytes));
    assert_eq!(package.sha256_hex(), digest::hex(&digest::sha256(&bytes)));
}

#[test]
fn the_same_files_make_the_same_package_and_the_same_sha_256() {
    assert_eq!(good(), good());
    let once = Package::read(Cursor::new(good())).unwrap();
    let twice = Package::read(Cursor::new(good())).unwrap();
    assert_eq!(once.sha256(), twice.sha256());
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", MANIFEST.as_bytes())
        .unwrap()
        .file("lib/invert.dll", &library())
        .unwrap()
        .file("README.md", b"# Invert, again\n")
        .unwrap();
    let other = Package::read(Cursor::new(writer.finish().unwrap())).unwrap();
    assert_ne!(once.sha256(), other.sha256());
}

#[test]
fn the_writer_refuses_a_name_the_reader_would_and_writes_slashes() {
    let mut writer = Writer::new();
    for name in ["../x", "/x", "a//b", "C:x", "NUL", "a.", "a:b", ""] {
        let error = writer.file(name, b"").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{name}");
    }
    // A backslash is a separator, written as `/`.
    writer
        .file("manifest.toml", MANIFEST.as_bytes())
        .unwrap()
        .file("lib\\invert.dll", &library())
        .unwrap();
    let bytes = writer.finish().unwrap();
    let package = Package::read(Cursor::new(bytes.clone())).unwrap();
    assert_eq!(package.entries()[1].name, "lib/invert.dll");
    let raw_name = b"lib/invert.dll";
    assert!(bytes.windows(raw_name.len()).any(|w| w == raw_name));
    assert!(!bytes.windows(14).any(|w| w == b"lib\\invert.dll"));
}

#[test]
fn folders_are_taken_and_said_to_be_folders() {
    let mut entries = vec![Raw::folder("lib/")];
    entries.extend(sound());
    entries.push(Raw::stored("empty\\", b"").dos(0x10));
    let package = Package::read(Cursor::new(raw::zip(&entries))).unwrap();
    assert!(package.entries()[0].folder);
    assert_eq!(package.entries()[0].name, "lib");
    assert!(
        package.entries()[3].folder,
        "a folder named with a backslash"
    );
    assert_eq!(package.entries()[3].name, "empty");
}

#[test]
fn a_python_package_needs_its_project_and_its_lock_file() {
    let manifest = python();
    let mut entries = vec![
        Raw::stored("manifest.toml", manifest.as_bytes()),
        Raw::stored("pyproject.toml", b"[project]\nname = \"invert\"\n"),
    ];
    refused_by(
        raw::zip(&entries),
        Guard::Missing,
        "the manifest needs `uv.lock`, which isn't in the package",
    );
    entries.push(Raw::stored("uv.lock", b"version = 1\n"));
    let package = Package::read(Cursor::new(raw::zip(&entries))).unwrap();
    assert_eq!(
        package.manifest().code.paths(),
        ["pyproject.toml", "uv.lock"]
    );
    // Its files are matched as Windows matches names.
    entries[2] = Raw::stored("UV.LOCK", b"version = 1\n");
    assert!(Package::read(Cursor::new(raw::zip(&entries))).is_ok());
}

#[test]
fn a_rust_package_needs_its_library_as_a_file() {
    let manifest = Raw::stored("manifest.toml", MANIFEST.as_bytes());
    refused_by(
        raw::zip(std::slice::from_ref(&manifest)),
        Guard::Missing,
        "needs `lib/invert.dll`",
    );
    refused_by(
        raw::zip(&[manifest.clone(), Raw::folder("lib/invert.dll/")]),
        Guard::Missing,
        "needs `lib/invert.dll`",
    );
    // Matched as Windows matches names, and its headers read through any case.
    let package = raw::zip(&[manifest, Raw::deflated("Lib\\Invert.DLL", &library())]);
    assert!(Package::read(Cursor::new(package)).is_ok());
    let package = raw::zip(&[
        Raw::stored("manifest.toml", MANIFEST.as_bytes()),
        Raw::deflated("LIB/INVERT.DLL", &raw::elf()),
    ]);
    refused_by(package, Guard::Platform, "ELF");
}

#[test]
fn a_library_must_be_an_x86_64_dll() {
    let pe = |machine: u16, characteristics: u16, magic: u16| {
        let mut bytes = raw::pe(machine, characteristics, magic);
        bytes.resize(4_096, 0xcc);
        bytes
    };
    let mut far = library();
    far[0x3c..0x40].copy_from_slice(&5_000_u32.to_le_bytes());
    far.resize(8_192, 0xcc);
    let mut short = library();
    short.truncate(2_048);
    short[0x3c..0x40].copy_from_slice(&3_000_u32.to_le_bytes());
    let mut unsigned = library();
    unsigned[raw::PE_AT] = b'X';
    let mut unmarked = library();
    unmarked[..2].copy_from_slice(b"ZM");
    for (bytes, why) in [
        (raw::elf(), "is an ELF file, as Linux's libraries are"),
        (b"#!/bin/sh\necho hello\n".to_vec(), "isn't a PE image"),
        (Vec::new(), "isn't a PE image"),
        (library()[..40].to_vec(), "isn't a PE image"),
        (
            library()[..0x90].to_vec(),
            "ends before the PE header its MS-DOS header puts at byte 128",
        ),
        (short, "ends before the PE header"),
        (
            far,
            "puts its PE header at byte 5000, past its first 4096 bytes",
        ),
        (unsigned, "has no PE header where its MS-DOS header says"),
        (unmarked, "it doesn't begin with an MS-DOS header"),
        (pe(0x014c, 0x2102, 0x10b), "is built for x86"),
        (pe(0xaa64, 0x2022, 0x20b), "is built for Arm64"),
        (pe(0x01c4, 0x2022, 0x20b), "is built for Arm"),
        (pe(0xa64e, 0x2022, 0x20b), "is built for Arm64X"),
        (pe(0x5064, 0x2022, 0x20b), "is built for RISC-V"),
        (pe(0x1234, 0x2022, 0x20b), "is built for machine 0x1234"),
        (
            pe(0x8664, 0x2022, 0x10b),
            "is a 32-bit image, PE32, not PE32+",
        ),
        (pe(0x8664, 0x2022, 0x107), "its magic is 0x0107"),
        (pe(0x8664, 0x0022, 0x20b), "isn't a DLL: it is a program"),
        (pe(0x8664, 0x0000, 0x20b), "isn't a DLL"),
    ] {
        let refusal = refused(with_library(&bytes));
        assert_eq!(refusal.guard, Guard::Platform, "{why}: {refusal}");
        assert!(
            refusal.reason.contains(why),
            "`{refusal}` doesn't say `{why}`"
        );
        assert!(
            refusal.reason.contains("Tetera runs on Windows on x86-64"),
            "{refusal}"
        );
    }
    assert!(Package::read(Cursor::new(with_library(&library()))).is_ok());
    // Its PE header at the very end of what is read: still read.
    let mut edge = library();
    let at = crate::platform::HEAD - 26;
    edge[0x3c..0x40].copy_from_slice(&(at as u32).to_le_bytes());
    edge[at..at + 26].copy_from_slice(&library()[raw::PE_AT..raw::PE_AT + 26]);
    assert!(Package::read(Cursor::new(with_library(&edge))).is_ok());
}

#[test]
fn a_python_package_has_no_platform_to_check() {
    let entries = [
        Raw::stored("manifest.toml", python().as_bytes()),
        Raw::stored("pyproject.toml", b""),
        Raw::stored("uv.lock", b""),
        Raw::stored("lib/invert.dll", &raw::elf()),
    ];
    let package = Package::read(Cursor::new(raw::zip(&entries))).unwrap();
    assert!(matches!(package.manifest().code, Code::Python { .. }));
}

#[test]
fn what_isnt_a_zip_from_its_first_byte_is_refused() {
    refused_by(b"not a zip at all".to_vec(), Guard::Zip, "isn't a ZIP");
    refused_by(Vec::new(), Guard::Zip, "isn't a ZIP");
    let mut prefixed = b"MZ, a self-extracting program\n".to_vec();
    prefixed.extend(hostile([]));
    refused_by(prefixed, Guard::Zip, "from its first byte");
}

#[test]
fn a_package_needs_a_sound_manifest_at_its_root() {
    refused_by(
        raw::zip(&[Raw::deflated("lib/invert.dll", &library())]),
        Guard::Manifest,
        "has no `manifest.toml` at its root",
    );
    refused_by(
        raw::zip(&[Raw::stored("docs/manifest.toml", MANIFEST.as_bytes())]),
        Guard::Manifest,
        "has no `manifest.toml` at its root",
    );
    refused_by(
        raw::zip(&[Raw::deflated("manifest.toml", &vec![b'#'; (1 << 20) + 1])]),
        Guard::Manifest,
        "more than 1048576",
    );
    let mut largest = MANIFEST.to_owned();
    largest.push('#');
    largest.push_str(&"x".repeat((1 << 20) - largest.len()));
    let bytes = raw::zip(&[
        Raw::deflated("manifest.toml", largest.as_bytes()),
        Raw::deflated("lib/invert.dll", &library()),
    ]);
    assert!(
        Package::read(Cursor::new(bytes)).is_ok(),
        "a manifest of 1 MiB exactly"
    );
    refused_by(
        raw::zip(&[Raw::stored("manifest.toml", &[0xff, 0xfe, 0x00])]),
        Guard::Manifest,
        "isn't UTF-8",
    );
    refused_by(
        raw::zip(&[Raw::stored(
            "manifest.toml",
            with("\"^1.0.0-alpha.2\"", "\"^2\"").as_bytes(),
        )]),
        Guard::Api,
        "needs the extension API ^2",
    );
    // Its name matched as Windows matches names.
    let bytes = raw::zip(&[
        Raw::stored("Manifest.TOML", MANIFEST.as_bytes()),
        Raw::deflated("lib/invert.dll", &library()),
    ]);
    assert!(Package::read(Cursor::new(bytes)).is_ok());
}

#[test]
fn a_name_that_climbs_out_is_refused() {
    for name in [
        "../evil.dll",
        "lib/../../evil.dll",
        "lib/..",
        "..\\evil.dll",
        "lib\\..\\..\\evil.dll",
    ] {
        refused_by(
            hostile([Raw::stored(name, b"x")]),
            Guard::Traversal,
            &format!("`{name}` climbs out of the package with `..`"),
        );
    }
    for name in [
        "/etc/evil.sh",
        "\\Windows\\System32\\evil.dll",
        "\\\\server\\share\\evil.dll",
    ] {
        refused_by(
            hostile([Raw::stored(name, b"x")]),
            Guard::Traversal,
            "is an absolute path",
        );
    }
    for name in ["C:/Windows/evil.dll", "c:evil.dll", "D:\\evil.dll"] {
        refused_by(
            hostile([Raw::stored(name, b"x")]),
            Guard::Traversal,
            "names a drive",
        );
    }
}

#[test]
fn a_name_that_isnt_a_plain_relative_path_is_refused() {
    for (name, why) in [
        ("lib//evil.dll", "has an empty part"),
        ("lib\\\\evil.dll", "has an empty part"),
        ("./evil.dll", "has a `.` part"),
        ("evil\u{1b}[2J.dll", "has a control character"),
        ("evil\n.dll", "has a control character"),
        ("evil\0.dll", "has a control character"),
    ] {
        refused_by(hostile([Raw::stored(name, b"x")]), Guard::Name, why);
    }
    let long = "x".repeat(256);
    refused_by(
        hostile([Raw::stored(&format!("docs/{long}"), b"x")]),
        Guard::Name,
        "has a part of 256 characters, more than Windows' 255",
    );
    let mut latin1 = Raw::stored("x", b"x");
    latin1.name = b"caf\xe9.txt".to_vec();
    refused_by(hostile([latin1]), Guard::Name, "isn't UTF-8");
    let mut empty = Raw::stored("x", b"");
    empty.name = Vec::new();
    refused_by(hostile([empty]), Guard::Name, "an empty name");
}

#[test]
fn a_name_windows_keeps_or_reads_as_another_is_refused() {
    for (name, why) in [
        ("CON", "`CON`, a name Windows keeps for a device"),
        (
            "lib/nul.txt",
            "`nul.txt`, a name Windows keeps for a device",
        ),
        ("aux.c", "a name Windows keeps for a device"),
        ("docs/Com1.md", "a name Windows keeps for a device"),
        ("lpt9", "a name Windows keeps for a device"),
        ("COM¹.txt", "a name Windows keeps for a device"),
        ("prn .txt", "a name Windows keeps for a device"),
        ("conout$", "a name Windows keeps for a device"),
        ("notes.", "ending in a dot or a space"),
        ("notes /a.md", "ending in a dot or a space"),
        ("docs./a.md", "ending in a dot or a space"),
        ("data:stream", "has a `:`"),
        ("what?.md", "has `?`, which Windows keeps"),
        ("a*.md", "has `*`"),
        ("a<b", "has `<`"),
        ("a>b", "has `>`"),
        ("a\"b", "has `\"`"),
        ("a|b", "has `|`"),
    ] {
        refused_by(hostile([Raw::stored(name, b"x")]), Guard::Reserved, why);
    }
    // What only looks like one is taken.
    let fine = [
        "console.md",
        "nuL1.txt",
        "com10",
        "lptx",
        ".gitignore",
        "a.b.c",
        "my file.txt",
    ];
    let package = hostile(fine.map(|name| Raw::stored(name, b"x")));
    assert!(Package::read(Cursor::new(package)).is_ok());
}

#[test]
fn links_reparse_points_and_whatever_isnt_a_file_or_a_folder_are_refused() {
    let mut link = Raw::stored("lib/invert2.dll", b"C:\\Windows\\System32\\evil.dll");
    link.mode = 0o120_777;
    refused_by(
        hostile([link]),
        Guard::Link,
        "`lib/invert2.dll` is a symbolic link",
    );
    for mode in [0o010_644, 0o060_644, 0o140_755, 0o020_644] {
        let mut odd = Raw::stored("odd", b"");
        odd.mode = mode;
        refused_by(
            hostile([odd]),
            Guard::Link,
            "is neither a file nor a folder",
        );
    }
    // A junction or a symbolic link as Windows' tools say one.
    for attributes in [0x400, 0x410, 0x420] {
        refused_by(
            hostile([Raw::stored("junction", b"").dos(attributes)]),
            Guard::Link,
            "`junction` is a reparse point",
        );
    }
    // Windows' own attributes otherwise are taken: read-only, hidden, archive, a folder.
    let taken = [
        Raw::stored("hidden.txt", b"x").dos(0x22),
        Raw::stored("read-only.txt", b"x").dos(0x01),
        Raw::stored("docs/", b"").dos(0x10),
    ];
    assert!(Package::read(Cursor::new(hostile(taken))).is_ok());
}

#[test]
fn an_encrypted_entry_is_refused() {
    let mut secret = Raw::stored("secret.bin", b"x");
    secret.flags = 1;
    refused_by(
        hostile([secret]),
        Guard::Encrypted,
        "`secret.bin` is encrypted",
    );
}

#[test]
fn only_stored_and_deflated_entries_are_read() {
    for method in [12, 14, 93, 95, 99] {
        let mut odd = Raw::stored("data.bin", b"x");
        odd.method = method;
        refused_by(
            hostile([odd]),
            Guard::Method,
            "only stored and deflated are read",
        );
    }
}

#[test]
fn a_bomb_that_says_less_than_it_unpacks_is_refused() {
    let bomb = Raw::deflated("weights.bin", &vec![0; 1 << 20]).saying(1_024);
    refused_by(
        hostile([bomb]),
        Guard::Overrun,
        "`weights.bin` unpacks to more than the 1024 bytes it says",
    );
}

#[test]
fn the_readers_own_limit_holds_whatever_unpacks_the_entry() {
    let entry = Entry {
        name: "weights.bin".into(),
        size: 10,
        folder: false,
    };
    let copy = |n: usize| {
        let mut out = Vec::new();
        copy_exactly(Cursor::new(vec![7; n]), &entry, &mut out).map(|()| out.len())
    };
    assert_eq!(copy(10), Ok(10));
    let refusal = copy(11).unwrap_err();
    assert_eq!(refusal.guard, Guard::Overrun, "{refusal}");
    assert!(refusal.reason.contains("more than the 10 bytes it says"));
    let refusal = copy(9).unwrap_err();
    assert_eq!(refusal.guard, Guard::Checksum, "{refusal}");
    assert!(
        refusal
            .reason
            .contains("unpacks to 9 bytes, not the 10 it says")
    );
}

#[test]
fn an_entry_that_unpacks_to_less_than_it_says_is_refused() {
    let short = Raw::deflated("weights.bin", &[7; 100]).saying(1_000);
    refused_by(hostile([short]), Guard::Checksum, "weights.bin");
}

#[test]
fn a_bad_checksum_is_refused() {
    let mut stored = Raw::stored("data.bin", b"the data");
    stored.crc ^= 1;
    refused_by(
        hostile([stored]),
        Guard::Checksum,
        "`data.bin` fails its checksum",
    );
    let mut deflated = Raw::deflated("data.bin", &[1; 70_000]);
    deflated.crc ^= 1;
    refused_by(hostile([deflated]), Guard::Checksum, "fails its checksum");
    let mut broken = Raw::deflated("data.bin", b"the data");
    broken.data[0] = 0b110;
    refused_by(hostile([broken]), Guard::Checksum, "doesn't inflate");
}

#[test]
fn names_the_same_as_windows_reads_them_are_refused() {
    refused_by(
        hostile([
            Raw::stored("README.md", b"a"),
            Raw::stored("README.md", b"b"),
        ]),
        Guard::Duplicate,
        "two entries have the same name",
    );
    refused_by(
        hostile([
            Raw::stored("README.md", b"a"),
            Raw::stored("readme.MD", b"b"),
        ]),
        Guard::Duplicate,
        "`README.md` and `readme.MD` are the same name on Windows, which ignores case",
    );
    refused_by(
        hostile([
            Raw::stored("docs/a.md", b"a"),
            Raw::stored("docs\\a.md", b"b"),
        ]),
        Guard::Duplicate,
        "`docs/a.md` and `docs\\a.md` are the same name",
    );
    // Beyond ASCII, as Windows folds them.
    refused_by(
        hostile([
            Raw::stored("straße.md", b"a"),
            Raw::stored("STRAßE.md", b"b"),
        ]),
        Guard::Duplicate,
        "are the same name",
    );
    refused_by(
        hostile([Raw::folder("docs/"), Raw::stored("docs", b"a file")]),
        Guard::Duplicate,
        "are the same name",
    );
}

#[test]
fn folders_differing_by_case_alone_are_refused() {
    refused_by(
        hostile([
            Raw::stored("docs/a.md", b"a"),
            Raw::stored("Docs/b.md", b"b"),
        ]),
        Guard::Duplicate,
        "`docs` and `Docs` are the same folder on Windows, and differ only in case",
    );
    refused_by(
        hostile([Raw::folder("Docs/"), Raw::stored("docs/a/b.md", b"b")]),
        Guard::Duplicate,
        "the same folder on Windows",
    );
    // The same folder, spelled the same, by its entry and its files: taken.
    let taken = [
        Raw::folder("docs/"),
        Raw::stored("docs/a.md", b"a"),
        Raw::stored("docs\\b.md", b"b"),
    ];
    assert!(Package::read(Cursor::new(hostile(taken))).is_ok());
}

#[test]
fn a_file_where_another_entry_needs_a_folder_is_refused() {
    refused_by(
        hostile([
            Raw::stored("docs", b"a file"),
            Raw::stored("docs/guide.md", b""),
        ]),
        Guard::Duplicate,
        "`docs/guide.md` needs `docs` to be a folder, and it is a file",
    );
    refused_by(
        hostile([
            Raw::stored("Docs", b"a file"),
            Raw::stored("docs/a/b.md", b""),
        ]),
        Guard::Duplicate,
        "needs `docs` to be a folder",
    );
}

#[test]
fn too_many_entries_are_refused() {
    let many = (0..10_000).map(|n| Raw::stored(&format!("data/{n:05}"), b""));
    refused_by(
        hostile(many),
        Guard::Entries,
        "the package has 10002 entries, more than 10000",
    );
    let small = Limits {
        entries: 3,
        ..Limits::default()
    };
    let bytes = hostile([Raw::stored("a", b""), Raw::stored("b", b"")]);
    let refusal = Package::read_with(Cursor::new(bytes), small).unwrap_err();
    assert_eq!(refusal.guard, Guard::Entries, "{refusal}");
    let bytes = hostile([Raw::stored("a", b"")]);
    assert!(Package::read_with(Cursor::new(bytes), small).is_ok());
}

#[test]
fn too_many_bytes_unpacked_are_refused_before_any_is_unpacked() {
    // Each says 3 GiB, and holds 1 KiB: the directory alone refuses them.
    let big = |name| Raw::deflated(name, &[0; 1_024]).saying(3 << 30);
    refused_by(
        hostile([big("a.bin"), big("b.bin")]),
        Guard::Size,
        "the package unpacks to more than 4294967296 bytes",
    );
    // The sound entries, and 1,500 bytes more.
    let small = Limits {
        bytes: (MANIFEST.len() + 4_096 + 1_500) as u64,
        ..Limits::default()
    };
    let bytes = hostile([Raw::stored("a.bin", &[0; 2_048])]);
    let refusal = Package::read_with(Cursor::new(bytes), small).unwrap_err();
    assert_eq!(refusal.guard, Guard::Size, "{refusal}");
    let bytes = hostile([Raw::stored("a.bin", &[0; 1_024])]);
    assert!(Package::read_with(Cursor::new(bytes), small).is_ok());
    let bytes = hostile([Raw::stored("a.bin", &[0; 1_500])]);
    let exactly = Package::read_with(Cursor::new(bytes), small);
    assert!(exactly.is_ok(), "exactly the limit: {exactly:?}");
}

/// A package the writer makes, its README `size` bytes of zeros, deflated.
fn zeros(size: usize) -> Vec<u8> {
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", MANIFEST.as_bytes())
        .unwrap()
        .file("lib/invert.dll", &library())
        .unwrap()
        .file("zeros.bin", &vec![0; size])
        .unwrap();
    writer.finish().unwrap()
}

#[test]
fn an_entry_that_unpacks_too_many_times_its_packed_size_is_refused() {
    // Zeros deflate a thousand times over: past 1 MiB, refused; at 1 MiB, taken.
    refused_by(
        zeros((1 << 20) + 1),
        Guard::Ratio,
        "`zeros.bin` unpacks to 1048577 bytes from",
    );
    assert!(Package::read(Cursor::new(zeros(1 << 20))).is_ok());
    // Within the ratio, however large.
    let ratio = Limits {
        ratio: 2_000,
        ..Limits::default()
    };
    assert!(Package::read_with(Cursor::new(zeros(4 << 20)), ratio).is_ok());
    let past = Limits {
        ratio_past: 8 << 20,
        ..Limits::default()
    };
    assert!(Package::read_with(Cursor::new(zeros(4 << 20)), past).is_ok());
}

#[test]
fn entries_that_overlap_are_refused_as_a_bomb() {
    let mut again = Raw::deflated("weights-2.bin", &[1; 70_000]);
    again.reuse = Some(2);
    let bytes = hostile([Raw::deflated("weights.bin", &[1; 70_000]), again]);
    refused_by(bytes, Guard::Ratio, "two entries overlap");
}

#[test]
fn a_local_header_that_disagrees_with_the_directory_is_refused() {
    let mut liar = Raw::stored("notes.md", b"what the directory says");
    liar.local_name = Some(b"other.md".to_vec());
    refused_by(
        hostile([liar]),
        Guard::Zip,
        "an entry's local header disagrees with the package's directory",
    );
}

#[test]
fn a_refusal_becomes_an_invalid_argument_that_carries_it() {
    let error: Error = refused(b"nope".to_vec()).into();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        error
            .message()
            .starts_with("the package is refused by its zip guard: the package isn't a ZIP"),
        "{error}"
    );
    let refusal = Refusal::of(&error).expect("the refusal");
    assert_eq!(refusal.guard, Guard::Zip);
    assert!(Refusal::of(&Error::invalid_argument("not a refusal")).is_none());
}

#[test]
fn every_guard_has_its_name() {
    let names: Vec<_> = Guard::ALL.iter().map(|g| g.name()).collect();
    assert_eq!(
        names,
        [
            "zip",
            "entries",
            "size",
            "ratio",
            "traversal",
            "name",
            "reserved",
            "duplicate",
            "link",
            "encrypted",
            "method",
            "overrun",
            "checksum",
            "manifest",
            "api",
            "missing",
            "platform",
            "io"
        ]
    );
    assert_eq!(format!("[{:>9}]", Guard::Api), "[      api]");
    assert_eq!(
        Refusal::new(Guard::Name, "why").to_string(),
        "why",
        "a refusal says why"
    );
}

#[test]
fn a_package_unpacks_into_a_fresh_folder_as_it_was_checked() {
    let scratch = super::Scratch::new();
    let mut entries = sound();
    entries.extend([
        Raw::folder("docs/"),
        Raw::stored("docs/a/b.md", b"# B\n"),
        Raw::stored("docs\\c.md", b"# C\n"),
    ]);
    let bytes = raw::zip(&entries);
    let package = Package::read(Cursor::new(bytes.clone())).unwrap();
    let into = scratch.0.join("1.2.3");
    package.unpack(Cursor::new(bytes.clone()), &into).unwrap();
    assert_eq!(
        std::fs::read_to_string(into.join("manifest.toml")).unwrap(),
        MANIFEST
    );
    assert_eq!(
        std::fs::read(into.join("lib").join("invert.dll")).unwrap(),
        library()
    );
    assert_eq!(
        std::fs::read(into.join("docs").join("a").join("b.md")).unwrap(),
        b"# B\n"
    );
    assert_eq!(
        std::fs::read(into.join("docs").join("c.md")).unwrap(),
        b"# C\n"
    );
    assert!(into.join("docs").is_dir());
    // Into an empty folder that is there already: refused, as it isn't a fresh one.
    let empty = scratch.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    let error = (package.unpack(Cursor::new(bytes.clone()), &empty)).unwrap_err();
    assert!(error.message().contains("can't be written"), "{error}");
    assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);
    // Into a folder that is there already: refused.
    let error = package.unpack(Cursor::new(bytes), &into).unwrap_err();
    assert!(error.message().contains("can't be written"), "{error}");
    // Other bytes than those read: refused before a byte is written.
    let elsewhere = scratch.0.join("other");
    let error = package.unpack(Cursor::new(good()), &elsewhere).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        error
            .message()
            .contains("the package changed after it was read")
    );
    assert!(!elsewhere.exists());
}

#[test]
fn a_file_already_where_an_entry_goes_is_never_replaced() {
    // As a short name Windows gave another entry's file might be, or another process's file.
    let scratch = super::Scratch::new();
    let bytes = good();
    let package = Package::read(Cursor::new(bytes.clone())).unwrap();
    let into = scratch.0.join("1.2.3");
    let planted = into.join("README.md");
    let error = package
        .unpack_with(Cursor::new(bytes), &into, &mut |entry| {
            if entry.name == "README.md" {
                std::fs::write(&planted, b"planted").unwrap();
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Internal, "{error}");
    assert!(error.message().contains("can't be written"), "{error}");
    assert_eq!(std::fs::read(&planted).unwrap(), b"planted");
}

#[test]
fn a_package_unpacks_into_a_folder_past_windows_old_limit_of_260() {
    let scratch = super::Scratch::new();
    let deep = format!("docs/{}/{}/notes.md", "a".repeat(120), "b".repeat(120));
    let bytes = hostile([Raw::stored(&deep, b"deep")]);
    let package = Package::read(Cursor::new(bytes.clone())).unwrap();
    let into = scratch.0.join("x".repeat(40)).join("1.2.3");
    std::fs::create_dir_all(into.parent().unwrap()).unwrap();
    package.unpack(Cursor::new(bytes), &into).unwrap();
    let path = crate::names::local(&into, &deep);
    assert!(path.as_os_str().len() > 260, "{}", path.display());
    assert_eq!(std::fs::read(&path).unwrap(), b"deep");
}

#[test]
fn the_python_table_is_read_from_a_package() {
    let text = MANIFEST.replace("[rust]\nlibrary = \"lib/invert.dll\"\n", PYTHON);
    let entries = [
        Raw::stored("manifest.toml", text.as_bytes()),
        Raw::stored("pyproject.toml", b""),
        Raw::stored("uv.lock", b""),
    ];
    let package = Package::read(Cursor::new(raw::zip(&entries))).unwrap();
    assert_eq!(
        package.manifest().code,
        Code::Python {
            entry: "invert".into(),
            requires_python: ">=3.12".into()
        }
    );
}
