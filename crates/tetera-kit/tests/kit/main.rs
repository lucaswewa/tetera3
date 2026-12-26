//! The kit's tests (P2.13): extensions made, packed and checked, the samples among them, and
//! the samples run in the server.
//!
//! - [`made`]: a new extension from each template, its names filled in; what can't be made.
//! - [`packed`]: packages of each language, with their files and no others; what can't be
//!   packed, the package that was there kept; a package checked as the server checks one.
//! - [`samples`]: each sample in `extensions/samples` is what `new` makes.
//! - [`command_line`]: the program, what it says and exits with.
//! - [`server`]: each sample, packed by the kit and installed, runs in the workspace's own
//!   server, simulated, through the test kit (P1.16).
//!
//! **A test never calls cargo,** nor uv, nor the network. A Rust extension's library is one
//! that the gates build before the tests, as they build every library in the workspace,
//! found by [`library`], which fails its test naming the command that builds it if it isn't
//! there; the programs that build and check an extension, when a test runs them, are batch
//! files of its own, which say what a test needs them to ([`Scratch::program`]).
//!
//! Ported from Tetera's `crates/tetera-kit/src/tests.rs` and `tests/command_line.rs`.

mod command_line;
mod made;
mod packed;
mod samples;
mod server;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The workspace's root, where the samples are.
pub fn workspace() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    std::path::absolute(&root).unwrap_or(root)
}

/// A folder of the test's own, removed when it drops; a Cargo workspace, with a group folder
/// in its `extensions`, `mine`, where a new extension may be made.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// A folder of its own, in the system's temporary folder.
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("tetera-kit-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("extensions").join("mine")).unwrap();
        fs::write(path.join("Cargo.toml"), "[workspace]\n").unwrap();
        Self(path)
    }

    /// The group folder `name` of its `extensions`, which needn't be there yet.
    pub fn group(&self, name: &str) -> PathBuf {
        self.0.join("extensions").join(name)
    }

    /// A program of the test's own, `name.cmd` here, which runs `lines` as cmd.exe runs a
    /// batch file: a stand-in for uv or cargo. `@echo off` comes first.
    pub fn program(&self, name: &str, lines: &[&str]) -> PathBuf {
        let path = self.0.join(format!("{name}.cmd"));
        let text: String = (["@echo off"].iter().chain(lines))
            .map(|line| format!("{line}\r\n"))
            .collect();
        fs::write(&path, text).unwrap();
        path
    }

    /// A stand-in for uv, which says that every lock is what its project asks for.
    pub fn agreeing_uv(&self) -> PathBuf {
        self.program("agreeing-uv", &["exit /b 0"])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// Crate `name`'s library, as the gates build it before the tests, in the target folder this
/// test runs from: its test fails, naming the command that builds it, if it isn't built.
///
/// The workspace's libraries are in `target\<profile>`, and a test's binary below it: in
/// `build\<crate>\<hash>\out` as cargo lays the folder out now, in `deps` as it did before.
/// So a library is looked for in the running binary's folder and in each of the few above it,
/// as `tetera-ext-abi`'s tests look for theirs.
pub fn library(name: &str) -> PathBuf {
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    let folders = || running.ancestors().skip(1).take(ABOVE + 1);
    if let Some(found) = folders().map(|f| f.join(&file)).find(|path| path.is_file()) {
        return found;
    }
    // Where the build puts it: above the nearest `build` or `deps` folder.
    let profile = (folders())
        .find_map(|folder| match folder.file_name().and_then(OsStr::to_str) {
            Some("build" | "deps") => folder.parent(),
            _ => None,
        })
        .unwrap_or_else(|| running.parent().unwrap_or(Path::new(".")));
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    panic!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}{release}`, as \
         `cargo xtask gate quick` does before the tests",
        profile.join(file).display()
    );
}

/// Every file in `folder` and the folders in it, by its path from `folder` with `/`, and its
/// bytes; leaving out, in any folder, what uv, pytest, Python and the kit make there, as git
/// leaves them out.
pub fn files(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![(folder.to_path_buf(), String::new())];
    while let Some((next, prefix)) = folders.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let made = [".venv", ".pytest_cache", "__pycache__", "dist"];
            if made.contains(&name.as_str()) {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                folders.push((path, format!("{prefix}{name}/")));
            } else {
                found.push((format!("{prefix}{name}"), fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

/// The names of `files`, in order.
pub fn names(files: &[(String, u64)]) -> Vec<&str> {
    files.iter().map(|(name, _)| name.as_str()).collect()
}

#[test]
#[should_panic(expected = "build it with `cargo build -p ext-none`")]
fn a_test_whose_library_isnt_built_fails_naming_the_command_that_builds_it() {
    library("ext-none");
}
