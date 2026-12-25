//! The packages installed: each change, each across a start, and what a failure or a crash
//! leaves.

use super::raw::{self, Raw};
use super::{MANIFEST, Scratch, hostile, library, python, warnings, with};
use crate::installed::{INCOMING, STATE};
use crate::{Extensions, Guard, Install, Outcome, Package, Pending, Plan, Refusal, State, Writer};
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tetera_ext_api::core::ErrorKind;
use tetera_ext_api::serde_json;

pub(super) const ID: &str = "org.example.invert";

/// The sound package at `version`, its README saying `readme`.
pub(super) fn package(version: &str, readme: &str) -> Vec<u8> {
    let manifest = with("version = \"1.2.3\"", &format!("version = \"{version}\""));
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("lib/invert.dll", &library())
        .unwrap()
        .file("README.md", readme.as_bytes())
        .unwrap();
    writer.finish().unwrap()
}

/// A Python extension's package, its ID `id`.
pub(super) fn python_package(id: &str) -> Vec<u8> {
    let manifest = python().replace(ID, id);
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("pyproject.toml", b"[project]\nname = \"invert\"\n")
        .unwrap()
        .file("uv.lock", b"version = 1\n")
        .unwrap()
        .file("src/invert/__init__.py", b"")
        .unwrap();
    writer.finish().unwrap()
}

/// The packages' folder in a scratch data root.
pub(super) fn root(scratch: &Scratch) -> PathBuf {
    scratch.0.join("extensions")
}

pub(super) fn install(extensions: &Extensions, bytes: Vec<u8>) -> Install {
    extensions.install(Cursor::new(bytes)).unwrap()
}

fn state(root: &Path) -> State {
    serde_json::from_slice(&fs::read(root.join(ID).join(STATE)).unwrap()).unwrap()
}

pub(super) fn outcome(plan: &Plan) -> Option<(String, Outcome)> {
    plan.get(ID)
        .map(|p| (p.version().to_owned(), p.outcome.clone()))
}

fn loads(version: &str) -> Option<(String, Outcome)> {
    Some((version.into(), Outcome::Load))
}

/// The names in a folder, sorted.
pub(super) fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A file held open as a scanner might hold it, so that Windows won't delete it: shared for
/// reading only.
#[cfg(windows)]
fn hold(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

#[test]
fn a_package_installs_for_the_next_start_and_loads_at_it() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    assert!(extensions.plan().extensions.is_empty());
    assert_eq!(extensions.installed(), 0);
    assert_eq!(names(&root), [INCOMING]);
    assert_eq!(extensions.incoming(), root.join(INCOMING));
    assert_eq!(extensions.root(), root);
    assert!(format!("{extensions:?}").contains(&format!("{root:?}")));
    let bytes = package("1.2.3", "# Invert\n");
    let sha = Package::read(Cursor::new(bytes.clone()))
        .unwrap()
        .sha256_hex();
    let done = install(&extensions, bytes);
    assert_eq!(
        (done.id.as_str(), done.version.as_str(), done.changed),
        (ID, "1.2.3", true)
    );
    assert_eq!(done.sha256, sha);
    // Nothing loads until the next start.
    assert!(extensions.plan().extensions.is_empty());
    assert_eq!(outcome(&extensions.next().unwrap()), loads("1.2.3"));
    assert_eq!(
        extensions.pending().unwrap(),
        [Pending {
            id: ID.into(),
            now: None,
            next: loads("1.2.3")
        }]
    );
    let folder = root.join(ID);
    assert_eq!(names(&folder), ["1.2.3", STATE]);
    assert_eq!(
        fs::read(folder.join("1.2.3").join("lib").join("invert.dll")).unwrap(),
        library()
    );
    assert_eq!(
        fs::read_to_string(folder.join("1.2.3").join("manifest.toml")).unwrap(),
        MANIFEST
    );
    assert_eq!(
        state(&root),
        State {
            version: "1.2.3".into(),
            sha256: sha,
            enabled: true,
            remove: false
        }
    );
    drop(extensions);

    let extensions = Extensions::open(&root).unwrap();
    let planned = extensions.plan().get(ID).unwrap();
    assert_eq!(planned.outcome, Outcome::Load);
    assert_eq!(planned.version(), "1.2.3");
    assert_eq!(planned.manifest.as_ref().unwrap().id(), ID);
    assert_eq!(extensions.plan().loading().count(), 1);
    assert_eq!(extensions.installed(), 1);
    assert_eq!(extensions.loaded(), 0, "opening loads nothing");
    assert!(extensions.pending().unwrap().is_empty());
}

#[test]
fn the_same_package_again_changes_nothing_but_a_removal_which_it_withdraws() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    let before = fs::read(root.join(ID).join(STATE)).unwrap();
    let again = install(&extensions, package("1.2.3", "# Invert\n"));
    assert!(!again.changed);
    assert_eq!(fs::read(root.join(ID).join(STATE)).unwrap(), before);
    extensions.disable(ID).unwrap();
    extensions.remove(ID).unwrap();
    let again = install(&extensions, package("1.2.3", "# Invert\n"));
    assert!(again.changed);
    assert!(!state(&root).remove);
    assert!(!state(&root).enabled, "it keeps being disabled");
    assert_eq!(
        outcome(&extensions.next().unwrap()),
        Some(("1.2.3".into(), Outcome::Disabled))
    );
}

#[test]
fn the_same_id_and_version_from_another_package_is_refused() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    let error = extensions
        .install(Cursor::new(package("1.2.3", "# Invert, rebuilt\n")))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    assert!(
        error.message().contains(
            "org.example.invert 1.2.3 is installed from another package; give this one another version"
        ),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(root.join(ID).join("1.2.3").join("README.md")).unwrap(),
        "# Invert\n"
    );
}

#[test]
fn versions_are_compared_as_windows_compares_their_folders() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3-RC.1", "# Invert\n"));
    // Another version to semver, the same folder to Windows.
    let error = extensions
        .install(Cursor::new(package("1.2.3-rc.1", "# Invert\n")))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{error}");
    assert_eq!(state(&root).version, "1.2.3-RC.1");
    assert_eq!(names(&root.join(ID)), ["1.2.3-RC.1", STATE]);
}

/// A source that can't be read.
struct Failing;

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("the disk is gone"))
    }
}

impl Seek for Failing {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Ok(0)
    }
}

/// A package made to break `guard`, and no guard before it.
fn breaking(guard: Guard) -> Vec<u8> {
    let manifest = |text: &str| Raw::stored("manifest.toml", text.as_bytes());
    let with_raw = |mut raw: Raw, how: fn(&mut Raw)| {
        how(&mut raw);
        hostile([raw])
    };
    match guard {
        Guard::Zip => b"PK, and then not a ZIP".to_vec(),
        Guard::Entries => hostile((0..10_000).map(|n| Raw::stored(&format!("data/{n:05}"), b""))),
        Guard::Size => {
            let big = |name| Raw::deflated(name, &[0; 1_024]).saying(3 << 30);
            hostile([big("a.bin"), big("b.bin")])
        }
        Guard::Ratio => {
            let mut again = Raw::deflated("b.bin", &[1; 1_000]);
            again.reuse = Some(2);
            hostile([Raw::deflated("a.bin", &[1; 1_000]), again])
        }
        Guard::Traversal => hostile([Raw::stored("..\\..\\evil.dll", b"x")]),
        Guard::Name => hostile([Raw::stored("lib//evil.dll", b"x")]),
        Guard::Reserved => hostile([Raw::stored("lib/aux.dll", b"x")]),
        Guard::Duplicate => hostile([
            Raw::stored("README.md", b"a"),
            Raw::stored("readme.md", b"b"),
        ]),
        Guard::Link => with_raw(Raw::stored("lib/link.dll", b"C:\\Windows"), |r| {
            r.mode = 0o120_777;
        }),
        Guard::Encrypted => with_raw(Raw::stored("secret.bin", b"x"), |r| r.flags = 1),
        Guard::Method => with_raw(Raw::stored("data.bin", b"x"), |r| r.method = 12),
        Guard::Overrun => hostile([Raw::deflated("weights.bin", &[0; 1 << 16]).saying(16)]),
        Guard::Checksum => with_raw(Raw::stored("data.bin", b"the data"), |r| r.crc ^= 1),
        Guard::Manifest => raw::zip(&[Raw::deflated("lib/invert.dll", &library())]),
        Guard::Api => raw::zip(&[
            manifest(&with("\"^1.0.0-alpha.2\"", "\"^2\"")),
            Raw::deflated("lib/invert.dll", &library()),
        ]),
        Guard::Missing => raw::zip(&[manifest(MANIFEST)]),
        Guard::Platform => raw::zip(&[
            manifest(MANIFEST),
            Raw::deflated("lib/invert.dll", &raw::elf()),
        ]),
        Guard::Io => unreachable!("a source that can't be read is no package"),
    }
}

#[test]
fn every_guard_refuses_its_package_before_a_byte_is_written() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    for guard in Guard::ALL {
        let error = match guard {
            Guard::Io => extensions.install(Failing).unwrap_err(),
            guard => extensions
                .install(Cursor::new(breaking(guard)))
                .unwrap_err(),
        };
        assert_eq!(error.kind(), ErrorKind::InvalidArgument, "{guard}: {error}");
        let refusal = Refusal::of(&error).unwrap_or_else(|| panic!("{guard}: {error}"));
        assert_eq!(refusal.guard, guard, "{error}");
        assert!(
            error.message().contains(&format!("by its {guard} guard")),
            "{error}"
        );
        assert_eq!(names(&root), [INCOMING], "{guard}");
        assert!(names(&root.join(INCOMING)).is_empty(), "{guard}");
        assert_eq!(names(&scratch.0), ["extensions"], "{guard}");
    }
    assert!(extensions.next().unwrap().extensions.is_empty());
    assert!(extensions.pending().unwrap().is_empty());
}

#[test]
fn a_newer_version_is_installed_beside_and_the_older_cleared_at_the_next_start() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let extensions = Extensions::open(&root).unwrap();
    extensions.disable(ID).unwrap();
    install(&extensions, package("1.3.0", "# Invert 1.3\n"));
    // It keeps being disabled, and the version this start loaded stays until the next.
    assert_eq!(state(&root).version, "1.3.0");
    assert!(!state(&root).enabled);
    assert_eq!(names(&root.join(ID)), ["1.2.3", "1.3.0", STATE]);
    assert_eq!(
        extensions.pending().unwrap(),
        [Pending {
            id: ID.into(),
            now: loads("1.2.3"),
            next: Some(("1.3.0".into(), Outcome::Disabled)),
        }]
    );
    // The older one again, before the start: its folder may be in use.
    let error = extensions
        .install(Cursor::new(package("1.2.3", "# Invert\n")))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Busy);
    assert!(
        error.message().contains("kept until the next start"),
        "{error}"
    );
    drop(extensions);

    let extensions = Extensions::open(&root).unwrap();
    assert_eq!(names(&root.join(ID)), ["1.3.0", STATE]);
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.3.0".into(), Outcome::Disabled))
    );
}

#[test]
fn enable_disable_and_remove_change_only_the_next_start() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let start = || Extensions::open(&root).unwrap();

    let extensions = start();
    assert!(!extensions.disable(ID).unwrap().enabled);
    assert_eq!(outcome(extensions.plan()), loads("1.2.3"));
    assert_eq!(
        outcome(&extensions.next().unwrap()),
        Some(("1.2.3".into(), Outcome::Disabled))
    );
    drop(extensions);

    let extensions = start();
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.2.3".into(), Outcome::Disabled))
    );
    assert_eq!(extensions.installed(), 1);
    assert!(extensions.enable(ID).unwrap().enabled);
    assert_eq!(outcome(&extensions.next().unwrap()), loads("1.2.3"));
    assert!(extensions.remove(ID).unwrap().remove);
    assert_eq!(
        outcome(&extensions.next().unwrap()),
        Some(("1.2.3".into(), Outcome::Removed))
    );
    // Enabling withdraws the removal; removing asks it again.
    assert!(!extensions.enable(ID).unwrap().remove);
    assert!(extensions.remove(ID).unwrap().remove);
    assert!(root.join(ID).exists());
    drop(extensions);

    let extensions = start();
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.2.3".into(), Outcome::Removed))
    );
    assert_eq!(extensions.installed(), 0);
    assert!(!root.join(ID).exists());
    assert!(extensions.pending().unwrap().is_empty());
    drop(extensions);
    let extensions = start();
    assert!(extensions.plan().extensions.is_empty());

    // What isn't an ID reaches nothing outside the folder, even a state there.
    let outside = scratch.0.join("escape");
    fs::create_dir_all(&outside).unwrap();
    let kept = serde_json::to_vec(&State {
        version: "1.0.0".into(),
        sha256: String::new(),
        enabled: true,
        remove: false,
    })
    .unwrap();
    fs::write(outside.join(STATE), &kept).unwrap();
    for error in [
        extensions.enable(ID).unwrap_err(),
        extensions.disable(ID).unwrap_err(),
        extensions.remove(ID).unwrap_err(),
        extensions.remove("../escape").unwrap_err(),
        extensions.remove("con.example.x").unwrap_err(),
        extensions.enable("..\\escape").unwrap_err(),
        extensions.disable("..\\escape").unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");
    }
    assert_eq!(fs::read(outside.join(STATE)).unwrap(), kept);
}

#[test]
fn a_failure_part_way_through_an_install_leaves_nothing() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    for step in [
        "unpack manifest.toml",
        "unpack lib/invert.dll",
        "unpack README.md",
        "state",
    ] {
        extensions.fail_at(Some(step));
        let error = extensions
            .install(Cursor::new(package("1.2.3", "# Invert\n")))
            .unwrap_err();
        assert!(error.message().contains(step), "{step}: {error}");
        assert_eq!(names(&root), [INCOMING], "{step}");
        assert!(extensions.next().unwrap().extensions.is_empty(), "{step}");
    }
    extensions.fail_at(None);
    install(&extensions, package("1.2.3", "# Invert\n"));

    // An upgrade that fails leaves the version installed as it was.
    for step in ["unpack lib/invert.dll", "state"] {
        extensions.fail_at(Some(step));
        assert!(
            extensions
                .install(Cursor::new(package("1.3.0", "# Invert 1.3\n")))
                .is_err()
        );
        assert_eq!(state(&root).version, "1.2.3", "{step}");
        assert!(!root.join(ID).join("1.3.0").exists(), "{step}");
        assert_eq!(outcome(&extensions.next().unwrap()), loads("1.2.3"));
    }
    extensions.fail_at(None);
    install(&extensions, package("1.3.0", "# Invert 1.3\n"));
    assert_eq!(state(&root).version, "1.3.0");
}

#[test]
fn a_state_write_that_fails_part_way_leaves_the_last_state() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    extensions.fail_at(Some("state"));
    assert!(extensions.disable(ID).is_err());
    assert!(extensions.remove(ID).is_err());
    assert!(state(&root).enabled);
    assert!(!state(&root).remove);
    assert_eq!(outcome(&extensions.next().unwrap()), loads("1.2.3"));
    drop(extensions);
    // The torn new state, half of it written, is a leftover the start clears.
    let torn = fs::read(root.join(ID).join("state.json.new")).unwrap();
    assert!(torn.len() > 20, "{torn:?}");
    assert!(serde_json::from_slice::<State>(&torn).is_err());
    let extensions = Extensions::open(&root).unwrap();
    assert_eq!(outcome(extensions.plan()), loads("1.2.3"));
    assert_eq!(names(&root.join(ID)), ["1.2.3", STATE]);
}

#[test]
fn a_torn_state_is_refused_not_half_read() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    fs::write(root.join(ID).join(STATE), "{\"version\": \"1.2.3\", \"sha2").unwrap();
    let extensions = Extensions::open(&root).unwrap();
    let planned = extensions.plan().get(ID).unwrap();
    assert!(planned.state.is_none());
    assert_eq!(planned.version(), "");
    match &planned.outcome {
        Outcome::Failed(why) => assert!(why.contains("its state can't be read"), "{why}"),
        other => panic!("{other:?}"),
    }
    // Nothing is cleared from a package whose state can't be read.
    assert_eq!(names(&root.join(ID)), ["1.2.3", STATE]);
    assert!(extensions.enable(ID).is_err());
    // It can still be removed.
    assert!(extensions.remove(ID).unwrap().remove);
    drop(extensions);
    let extensions = Extensions::open(&root).unwrap();
    assert_eq!(extensions.plan().get(ID).unwrap().outcome, Outcome::Removed);
    assert!(!root.join(ID).exists());
}

#[test]
fn a_state_naming_no_version_fails_and_is_kept() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let mut tampered = state(&root);
    tampered.version = "..\\..\\elsewhere".into();
    fs::write(
        root.join(ID).join(STATE),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    let extensions = Extensions::open(&root).unwrap();
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Failed(why) => assert!(why.contains("which isn't one"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(names(&root.join(ID)), ["1.2.3", STATE]);
}

#[test]
fn what_a_crash_leaves_is_cleared_at_a_start() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let folder = root.join(ID);
    // A version half-unpacked that no state names, an older one, a state half-written.
    fs::create_dir_all(folder.join("1.3.0").join("lib")).unwrap();
    fs::write(folder.join("1.3.0").join("lib").join("half.dll"), b"MZ").unwrap();
    fs::create_dir_all(folder.join("0.9.0")).unwrap();
    fs::write(folder.join("state.json.new"), b"{\"vers").unwrap();
    // An install that stopped before its first state.
    let other = root.join("org.example.blur");
    fs::create_dir_all(other.join("0.3.0")).unwrap();
    fs::write(other.join("0.3.0").join("manifest.toml"), b"id = ").unwrap();
    fs::write(root.join(INCOMING).join("upload-1.tetx"), b"PK").unwrap();

    let extensions = Extensions::open(&root).unwrap();
    assert_eq!(names(&folder), ["1.2.3", STATE]);
    assert!(!other.exists());
    assert!(names(&root.join(INCOMING)).is_empty());
    assert_eq!(extensions.plan().extensions.len(), 1);
    assert_eq!(outcome(extensions.plan()), loads("1.2.3"));
}

#[cfg(windows)]
#[test]
fn what_windows_wont_let_a_start_remove_is_left_for_the_next_and_the_server_starts() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let folder = root.join(ID);
    fs::create_dir_all(folder.join("0.9.0")).unwrap();
    fs::write(folder.join("0.9.0").join("old.dll"), b"MZ").unwrap();
    fs::write(root.join(INCOMING).join("upload.tetx"), b"PK").unwrap();
    {
        let _old = hold(&folder.join("0.9.0").join("old.dll"));
        let _upload = hold(&root.join(INCOMING).join("upload.tetx"));
        let extensions = Extensions::open(&root).unwrap();
        assert_eq!(outcome(extensions.plan()), loads("1.2.3"));
        assert!(folder.join("0.9.0").exists());
    }
    let extensions = Extensions::open(&root).unwrap();
    assert_eq!(names(&folder), ["1.2.3", STATE]);
    assert!(names(&root.join(INCOMING)).is_empty());
    assert_eq!(outcome(extensions.plan()), loads("1.2.3"));
}

#[cfg(windows)]
#[test]
fn a_removal_that_fails_leaves_the_package_unloaded_and_the_next_start_tries_again() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    extensions.remove(ID).unwrap();
    drop(extensions);
    {
        // Its state held open, so that it stays whatever else the removal deletes.
        let _held = hold(&root.join(ID).join(STATE));
        let extensions = Extensions::open(&root).unwrap();
        let planned = extensions.plan().get(ID).unwrap();
        match &planned.outcome {
            Outcome::Failed(why) => assert!(
                why.contains("its removal failed, and the next start tries again"),
                "{why}"
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(extensions.plan().loading().count(), 0);
        // The next start will remove it: that is pending.
        assert_eq!(
            extensions.pending().unwrap(),
            [Pending {
                id: ID.into(),
                now: Some(("1.2.3".into(), planned.outcome.clone())),
                next: Some(("1.2.3".into(), Outcome::Removed)),
            }]
        );
    }
    let extensions = Extensions::open(&root).unwrap();
    // Whatever the failed removal left, it is gone now.
    assert!(!root.join(ID).exists());
    assert!(extensions.plan().loading().next().is_none());
}

#[test]
fn a_package_this_tetera_can_no_longer_take_is_refused_or_fails_its_plan() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    let version = root.join(ID).join("1.2.3");
    let manifest = version.join("manifest.toml");
    let planned = || {
        let extensions = Extensions::open(&root).unwrap();
        extensions.plan().get(ID).unwrap().outcome.clone()
    };
    let failed = |why: &str| match planned() {
        Outcome::Failed(said) => assert!(said.contains(why), "{said}"),
        other => panic!("{other:?}"),
    };
    fs::write(&manifest, with("\"^1.0.0-alpha.2\"", "\"^2\"")).unwrap();
    match planned() {
        Outcome::Refused { by, why } => {
            assert_eq!(by, Some(Guard::Api));
            assert!(why.contains("it needs the extension API ^2"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    fs::write(&manifest, with("org.example.invert", "org.example.other")).unwrap();
    failed("its folder holds org.example.other 1.2.3, not org.example.invert 1.2.3");
    fs::write(&manifest, with("\"1.2.3\"", "\"1.2.4\"")).unwrap();
    failed("its folder holds org.example.invert 1.2.4");
    fs::write(&manifest, MANIFEST).unwrap();
    assert_eq!(planned(), Outcome::Load);
    fs::remove_file(version.join("lib").join("invert.dll")).unwrap();
    failed(&format!(
        "its files are missing: {} isn't there",
        version.join("lib").join("invert.dll").display()
    ));
    fs::remove_dir_all(&version).unwrap();
    failed(&format!("its files are missing: {}", version.display()));
    let extensions = Extensions::open(&root).unwrap();
    assert!(
        extensions
            .plan()
            .get(ID)
            .unwrap()
            .outcome
            .words()
            .starts_with("fails: its files are missing: ")
    );
}

#[test]
fn a_python_package_needs_its_environments_files_at_a_start() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, python_package(ID));
    drop(extensions);
    assert_eq!(
        outcome(Extensions::open(&root).unwrap().plan()),
        loads("1.2.3")
    );
    fs::remove_file(root.join(ID).join("1.2.3").join("uv.lock")).unwrap();
    match &Extensions::open(&root)
        .unwrap()
        .plan()
        .get(ID)
        .unwrap()
        .outcome
    {
        Outcome::Failed(why) => assert!(why.contains("uv.lock isn't there"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_isnt_a_packages_folder_is_left_alone() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    fs::create_dir_all(root.join("notes")).unwrap();
    fs::write(root.join("README.txt"), b"mine").unwrap();
    fs::write(root.join("org.example.file"), b"a file, not a folder").unwrap();
    fs::create_dir_all(root.join("Org.Example.Upper")).unwrap();
    // None of them is planned, removed or warned about, not even the file named like an
    // extension's folder.
    let (extensions, warned) = warnings(|| Extensions::open(&root).unwrap());
    assert!(warned.is_empty(), "{warned:?}");
    assert!(extensions.plan().extensions.is_empty());
    assert_eq!(
        names(&root),
        [
            INCOMING,
            "Org.Example.Upper",
            "README.txt",
            "notes",
            "org.example.file"
        ]
    );
}

#[test]
fn outcomes_say_themselves() {
    assert_eq!(Outcome::Load.words(), "loads");
    assert_eq!(Outcome::Disabled.words(), "disabled");
    assert_eq!(Outcome::Removed.words(), "removed");
    assert_eq!(Outcome::Failed("why".into()).words(), "fails: why");
    let refused = |by| Outcome::Refused {
        by,
        why: "why".into(),
    };
    assert_eq!(
        refused(Some(Guard::Api)).words(),
        "refused by its api guard: why"
    );
    assert_eq!(refused(None).words(), "refused: why");
}

#[test]
fn a_state_that_cant_be_read_for_another_reason_fails_and_is_kept() {
    let scratch = Scratch::new();
    let root = root(&scratch);
    let extensions = Extensions::open(&root).unwrap();
    install(&extensions, package("1.2.3", "# Invert\n"));
    drop(extensions);
    // A folder where the state should be: reading it fails, but not as missing.
    let path = root.join(ID).join(STATE);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let extensions = Extensions::open(&root).unwrap();
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Failed(why) => assert!(why.contains("can't be read"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(root.join(ID).join("1.2.3").exists());
}

#[test]
fn a_folder_that_cant_be_made_is_an_error() {
    let scratch = Scratch::new();
    let file = scratch.0.join("a file");
    fs::write(&file, b"not a folder").unwrap();
    let error = Extensions::open(&file.join("extensions")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Internal, "{error}");
    assert!(error.message().contains("can't be made"), "{error}");
}
