//! The SDK the host carries: every file of `python/tetera_ext`'s package and no other, of the
//! version and protocol the host speaks, written once into a folder named for what it holds.

use super::Scratch;
use crate::channel::MAX_MESSAGE;
use crate::sdk::{self, FILES, PACKAGE, PROTOCOL, VERSION};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

/// The SDK's package's folder, in the workspace.
fn package() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("python")
        .join("tetera_ext")
        .join("src")
        .join(PACKAGE)
}

#[test]
fn every_file_of_the_sdks_package_is_carried_and_no_other() {
    let mut there: Vec<String> = fs::read_dir(package())
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    there.sort();
    let carried: Vec<&str> = FILES.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        there, carried,
        "the SDK's files changed: name each in `sdk::FILES`"
    );
    for (name, text) in FILES {
        assert_eq!(
            fs::read_to_string(package().join(name)).unwrap(),
            text,
            "{name}"
        );
    }
}

#[test]
fn the_sdk_is_of_the_version_and_the_protocol_the_host_speaks() {
    let init = fs::read_to_string(package().join("__init__.py")).unwrap();
    assert!(
        init.contains(&format!("\n__version__ = \"{VERSION}\"\n")),
        "{init}"
    );
    let protocol = fs::read_to_string(package().join("protocol.py")).unwrap();
    assert!(protocol.contains(&format!("\nPROTOCOL = {PROTOCOL}\n")));
    assert!(protocol.contains("\nMAX_MESSAGE = 16 << 20\n"));
    assert_eq!(MAX_MESSAGE, 16 << 20);
}

#[test]
fn the_sdk_is_written_once_whole_in_a_folder_named_for_what_it_holds() {
    let scratch = Scratch::new();
    let written = sdk::written(&scratch.0).unwrap();
    assert_eq!(written, scratch.0.join("sdk").join(sdk::digest()));
    assert_eq!(sdk::digest().len(), 16);
    for (name, text) in FILES {
        let path = written.join(PACKAGE).join(name);
        assert_eq!(fs::read_to_string(&path).unwrap(), text, "{name}");
    }
    // As it is, the second time: what is there isn't written again.
    let marker = written.join(PACKAGE).join("worker.py");
    fs::write(&marker, "# kept").unwrap();
    assert_eq!(sdk::written(&scratch.0).unwrap(), written);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "# kept");
}

#[test]
fn writers_at_once_each_have_the_one_folder_and_leave_no_part_behind() {
    let scratch = Scratch::new();
    let folder = scratch.0.clone();
    let writers: Vec<_> = (0..4)
        .map(|_| {
            let folder = folder.clone();
            thread::spawn(move || sdk::written(&folder).unwrap())
        })
        .collect();
    let written: Vec<PathBuf> = writers.into_iter().map(|w| w.join().unwrap()).collect();
    assert!(written.iter().all(|w| *w == written[0]));
    let names: Vec<String> = fs::read_dir(scratch.0.join("sdk"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [sdk::digest()]);
}
