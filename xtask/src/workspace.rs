//! The workspace on disk: its root, its members, and its Rust files.

use crate::glob;
use std::fs;
use std::path::{Path, PathBuf};

/// The workspace's root: the folder above `xtask`.
pub fn root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| xtask.to_path_buf())
}

/// A workspace member: its folder, relative to the root, and its manifest's text.
pub struct Member {
    /// The member's folder, such as `crates/tetera-hal`.
    pub dir: String,
    /// Its `Cargo.toml`.
    pub manifest: String,
}

/// The members the root's `Cargo.toml` names, by its member patterns less its exclusions.
pub fn members(root: &Path) -> Result<Vec<Member>, String> {
    let text = read(&root.join("Cargo.toml"))?;
    let manifest: toml::Table = text.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
    let workspace = manifest
        .get("workspace")
        .and_then(|w| w.as_table())
        .ok_or("Cargo.toml has no [workspace]")?;
    let excluded = strings(workspace.get("exclude"));
    let mut dirs: Vec<String> = strings(workspace.get("members"))
        .iter()
        .flat_map(|pattern| expand(root, pattern))
        .filter(|dir| {
            !excluded
                .iter()
                .any(|e| dir == e || dir.starts_with(&format!("{e}/")))
        })
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs.into_iter()
        .map(|dir| {
            let manifest = read(&root.join(&dir).join("Cargo.toml"))?;
            Ok(Member { dir, manifest })
        })
        .collect()
}

fn strings(value: Option<&toml::Value>) -> Vec<String> {
    value
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The folders a member pattern such as `crates/*` names that hold a `Cargo.toml`.
fn expand(root: &Path, pattern: &str) -> Vec<String> {
    let mut found = vec![String::new()];
    for segment in pattern.split('/') {
        let mut next = Vec::new();
        for base in &found {
            let base_path = root.join(base);
            if segment.contains(['*', '?']) {
                let Ok(entries) = fs::read_dir(&base_path) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if entry.path().is_dir() && glob::name_matches(segment, &name) {
                        next.push(join(base, &name));
                    }
                }
            } else if base_path.join(segment).is_dir() {
                next.push(join(base, segment));
            }
        }
        found = next;
    }
    found.retain(|dir| root.join(dir).join("Cargo.toml").is_file());
    found
}

fn join(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}/{name}")
    }
}

/// A file's text, or an error naming the file.
pub fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every `.rs` file beneath `dir`, relative to the root, skipping build output, the app's
/// dependencies and hidden folders.
pub fn rust_files(root: &Path, dir: &str) -> Vec<String> {
    let mut files = Vec::new();
    walk(root, dir, &mut files);
    files.sort();
    files
}

fn walk(root: &Path, dir: &str, files: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(root.join(dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = join(dir, &name);
        if entry.path().is_dir() {
            if name != "target" && name != "node_modules" && !name.starts_with('.') {
                walk(root, &path, files);
            }
        } else if name.ends_with(".rs") {
            files.push(path);
        }
    }
}
