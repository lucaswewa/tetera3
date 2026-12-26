//! A package, read as the server reads one it is given: by every guard of `tetera-ext-host`
//! (ADR-0028), from what the ZIP holds and how its names are written to its manifest, the
//! extension API it asks for and, for a Rust extension, its library's platform.
//!
//! What only loading it can say, whether its code registers what its manifest provides, the
//! server says at its next start, in its `extensions` Thing's `plan` and its log.

use crate::at;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use tetera_ext_host::{Manifest, Package};

/// A package that the server would install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// Where it is.
    pub path: PathBuf,
    /// Its manifest, read and checked.
    pub manifest: Manifest,
    /// Its files, each with its size unpacked, as the package lists them.
    pub files: Vec<(String, u64)>,
    /// Its size, bytes.
    pub bytes: u64,
    /// Its SHA-256, in hex, as the server names an install by.
    pub sha256: String,
}

/// Reads the package at `path` as the server reads one it is given: what it holds, or why the
/// server would refuse it, naming the guard.
pub fn check(path: &Path) -> Result<Checked, String> {
    let bytes = fs::read(path).map_err(|e| at("reading", path, e))?;
    let package = Package::read(Cursor::new(&bytes)).map_err(|why| {
        format!(
            "the server would refuse it: {} (the `{}` guard)",
            why.reason, why.guard
        )
    })?;
    let files = (package.entries().iter())
        .filter(|entry| !entry.folder)
        .map(|entry| (entry.name.clone(), entry.size))
        .collect();
    Ok(Checked {
        path: path.to_owned(),
        manifest: package.manifest().clone(),
        files,
        bytes: bytes.len() as u64,
        sha256: package.sha256_hex(),
    })
}
