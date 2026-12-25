//! The packages' tests: the manifest, the reader's guards, Windows' names, the platform, the
//! writer, the packages installed and their loading.

mod fixtures;
mod installed;
mod libraries;
mod loading;
mod manifest;
mod names;
mod package;
mod raw;
mod settings;

use crate::{Package, Refusal, Writer};
use raw::Raw;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A folder of the test's own, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("tetera-ext-host-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A sound manifest for a Rust extension, every field given.
const MANIFEST: &str = r#"[extension]
id = "org.example.invert"
name = "Invert"
publisher = "Example"
version = "1.2.3"
license = "MIT OR Apache-2.0"
description = "Inverts an image's samples."
extension_api = "^1.0.0-alpha.2"
permissions = ["gpu"]

[extension.provides]
nodes = ["example.invert"]

[rust]
library = "lib/invert.dll"
"#;

/// The sound manifest's code, as a Python extension's.
const PYTHON: &str = "[python]\nentry = \"invert\"\nrequires_python = \">=3.12\"\n";

/// The manifest with `from` replaced by `to`, which must be in it.
fn with(from: &str, to: &str) -> String {
    assert!(MANIFEST.contains(from), "`{from}` isn't in the manifest");
    MANIFEST.replace(from, to)
}

/// The manifest as a Python extension's.
fn python() -> String {
    with("[rust]\nlibrary = \"lib/invert.dll\"\n", PYTHON)
}

/// A library's bytes: an x86-64 DLL's headers, PE32+, and some more.
fn library() -> Vec<u8> {
    let mut bytes = raw::pe(0x8664, 0x2022, 0x20b);
    bytes.resize(4_096, 0xcc);
    bytes
}

/// A sound package, written by the writer.
fn good() -> Vec<u8> {
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", MANIFEST.as_bytes())
        .unwrap()
        .file("lib/invert.dll", &library())
        .unwrap()
        .file("README.md", b"# Invert\n")
        .unwrap();
    writer.finish().unwrap()
}

/// A sound package's entries, written by hand, for a hostile one to add to.
fn sound() -> Vec<Raw> {
    vec![
        Raw::stored("manifest.toml", MANIFEST.as_bytes()),
        Raw::deflated("lib/invert.dll", &library()),
    ]
}

/// The sound entries and `more`, zipped by hand.
fn hostile(more: impl IntoIterator<Item = Raw>) -> Vec<u8> {
    let mut entries = sound();
    entries.extend(more);
    raw::zip(&entries)
}

/// Why `bytes` are refused.
fn refused(bytes: Vec<u8>) -> Refusal {
    match Package::read(Cursor::new(bytes)) {
        Ok(package) => panic!(
            "a package was taken: {:?}",
            package
                .entries()
                .iter()
                .map(|e| &e.name)
                .collect::<Vec<_>>()
        ),
        Err(refusal) => refusal,
    }
}

/// What `f` gives, and the warnings and errors it logs, on this thread, each by its message.
fn warnings<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    let said = Arc::new(Mutex::new(Vec::new()));
    let given = tracing::subscriber::with_default(Warnings(said.clone()), f);
    let said = said.lock().unwrap().clone();
    (given, said)
}

/// A subscriber that keeps each warning's and error's message. It is written here, as the
/// crate takes nothing from `tracing-subscriber`.
struct Warnings(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if matches!(
            *event.metadata().level(),
            tracing::Level::WARN | tracing::Level::ERROR
        ) {
            let mut message = Message(String::new());
            event.record(&mut message);
            self.0.lock().unwrap().push(message.0);
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// An event's message.
struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}
