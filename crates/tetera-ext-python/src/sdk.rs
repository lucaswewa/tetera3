//! The SDK the workers import, `tetera_ext` (P2.11, ADR-0030), carried in the host: each
//! worker's is the host's own, so that the two ends of the protocol are always of one
//! version, and no extension's lock pins it.
//!
//! Its files are written once into a folder of their own beside the environments,
//! `sdk\<digest>\tetera_ext`, named for what they hold, and that folder is put on each
//! worker's `PYTHONPATH`. A folder is written whole under another name, then renamed, so that
//! a worker never sees half of one.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tetera_core::digest::{Sha256, hex};
use tetera_core::{Error, Result};

/// The SDK's version, which a worker's `hello` names: `tetera_ext.__version__`.
pub(crate) const VERSION: &str = "0.1.0";

/// The protocol's version, which a worker's `hello` names: `tetera_ext.protocol.PROTOCOL`.
pub(crate) const PROTOCOL: u64 = 1;

/// The package's name, and its folder's.
pub(crate) const PACKAGE: &str = "tetera_ext";

/// The SDK's files, in its package's folder: each one's name, and what it holds.
pub(crate) const FILES: [(&str, &str); 13] = [
    (
        "__init__.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/__init__.py"),
    ),
    (
        "errors.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/errors.py"),
    ),
    (
        "instrument.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/instrument.py"),
    ),
    (
        "nodes.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/nodes.py"),
    ),
    (
        "panels.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/panels.py"),
    ),
    (
        "ports.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/ports.py"),
    ),
    (
        "protocol.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/protocol.py"),
    ),
    (
        "py.typed",
        include_str!("../../../python/tetera_ext/src/tetera_ext/py.typed"),
    ),
    (
        "schema.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/schema.py"),
    ),
    (
        "shm.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/shm.py"),
    ),
    (
        "values.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/values.py"),
    ),
    (
        "worker.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/worker.py"),
    ),
    (
        "workflows.py",
        include_str!("../../../python/tetera_ext/src/tetera_ext/workflows.py"),
    ),
];

/// The folder of the SDK's files under `environments`, written if it isn't there: the
/// folder to put on a worker's `PYTHONPATH`, which holds `tetera_ext`.
pub(crate) fn written(environments: &Path) -> Result<PathBuf> {
    let sdks = environments.join("sdk");
    let folder = sdks.join(digest());
    if folder.join(PACKAGE).join(FILES[0].0).is_file() {
        return Ok(folder);
    }
    let failed = |what: &str, path: &Path, e: std::io::Error| {
        Error::internal(format!(
            "the SDK can't be written: {what} {}: {e}",
            path.display()
        ))
    };
    // Another process's, or another thread's, may be written beside it at the same time.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let partial = sdks.join(format!("{}.{}-{n}.partial", digest(), std::process::id()));
    let package = partial.join(PACKAGE);
    fs::create_dir_all(&package).map_err(|e| failed("making", &package, e))?;
    for (name, text) in FILES {
        let path = package.join(name);
        fs::write(&path, text).map_err(|e| failed("writing", &path, e))?;
    }
    match fs::rename(&partial, &folder) {
        Ok(()) => Ok(folder),
        // Another writer's came first: it holds the same files, as its name says.
        Err(_) if folder.join(PACKAGE).join(FILES[0].0).is_file() => {
            let _ = fs::remove_dir_all(&partial);
            Ok(folder)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&partial);
            Err(failed("naming", &folder, e))
        }
    }
}

/// The name of the folder for these files: the first 16 hexadecimal digits of the SHA-256
/// of their names and what they hold.
pub(crate) fn digest() -> String {
    let mut sha = Sha256::new();
    for (name, text) in FILES {
        for part in [name.as_bytes(), text.as_bytes()] {
            sha.update(&(part.len() as u64).to_le_bytes());
            sha.update(part);
        }
    }
    hex(&sha.finish())[..16].to_owned()
}
