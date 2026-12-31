//! The crate's unit tests: the channel, the frames, the settings, the SDK it carries, the
//! environments with a uv of the tests' own, what a worker's log keeps, what a worker
//! describes, a module's check, and the bytes of a part as a call gives them. `tests/python`
//! runs workers in Python.

mod calls;
mod channel;
mod environment;
mod frames;
mod log;
mod module;
mod sdk;
mod settings;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A folder of the test's own, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-ext-python-test-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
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
