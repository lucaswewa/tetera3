//! An extension's package, made from its folder.
//!
//! - **A Rust extension's** holds its manifest, its README and licence, and its library at
//!   the path its manifest's `[rust]` table names: built by cargo, in release, unless one
//!   built already is given ([`Tools::library`]).
//! - **A Python extension's** holds every file of its folder but its tests, its packages,
//!   what is hidden and what Python and uv make there; once uv says that its `uv.lock` is
//!   what its `pyproject.toml` asks for.
//!
//! Its files are packed in order of their names, with `tetera-ext-host`'s writer, so the
//! same files make the same package, byte for byte. It is read back as the server reads a
//! package it is given, by every guard, and written only then, so one that wouldn't install
//! isn't made, and a package of the same name that was there stays as it was.

use crate::at;
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tetera_ext_host::{Code, Manifest, Package, Writer};

/// The programs that build and check an extension, and what they are given.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// Cargo, which builds a Rust extension: `CARGO`'s, which cargo sets for what it runs,
    /// or the one on the path, when there is none.
    pub cargo: Option<PathBuf>,
    /// uv, which checks a Python extension's lock: found as the server finds it when there
    /// is none, by `TETERA_UV`, on the path, or where its installer puts it.
    pub uv: Option<PathBuf>,
    /// A Rust extension's library built already, packed in place of building one.
    pub library: Option<PathBuf>,
}

/// A package that was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    /// Where it is.
    pub path: PathBuf,
    /// Its extension's ID.
    pub id: String,
    /// Its extension's version.
    pub version: String,
    /// Its SHA-256, in hex.
    pub sha256: String,
    /// Its size, bytes.
    pub bytes: u64,
    /// Its files, each with its size unpacked, in order of their names.
    pub files: Vec<(String, u64)>,
}

/// A package's files: each one's name, `/`-separated, and its bytes.
type Files = Vec<(String, Vec<u8>)>;

/// Packs the extension in `folder` into `<id>-<version>.tetx` in `into`, or in the folder's
/// `dist` when none is given: what was made.
pub fn pack(folder: &Path, into: Option<&Path>, tools: &Tools) -> Result<Packed, String> {
    let path = folder.join(tetera_ext_host::package::MANIFEST);
    let text = fs::read_to_string(&path).map_err(|e| at("reading", &path, e))?;
    let manifest = Manifest::parse(&text).map_err(|why| why.reason)?;
    let mut files = match &manifest.code {
        Code::Rust { library } => {
            let mut files = rust_files(folder)?;
            let built = match &tools.library {
                Some(given) => given.clone(),
                None => tools.build(folder)?,
            };
            files.push((library.clone(), read(&built)?));
            files
        }
        Code::Python { .. } => {
            tools.check_lock(folder)?;
            python_files(folder)?
        }
    };
    files.sort();
    let mut writer = Writer::new();
    for (name, bytes) in &files {
        writer.file(name, bytes).map_err(|e| e.to_string())?;
    }
    let bytes = writer.finish().map_err(|e| e.to_string())?;
    let package = Package::read(Cursor::new(&bytes)).map_err(|why| {
        format!(
            "its package wouldn't install: {} (the `{}` guard)",
            why.reason, why.guard
        )
    })?;

    let into = into.map_or_else(|| folder.join("dist"), Path::to_owned);
    fs::create_dir_all(&into).map_err(|e| at("making the folder", &into, e))?;
    let path = into.join(format!("{}-{}.tetx", manifest.id(), manifest.version()));
    let partial = path.with_extension("tetx.part");
    let written = fs::write(&partial, &bytes).and_then(|()| fs::rename(&partial, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&partial);
        return Err(at("writing", &path, e));
    }
    Ok(Packed {
        path,
        id: manifest.id().to_owned(),
        version: manifest.version().to_string(),
        sha256: package.sha256_hex(),
        bytes: bytes.len() as u64,
        files: (files.into_iter())
            .map(|(name, bytes)| (name, bytes.len() as u64))
            .collect(),
    })
}

/// What a Rust extension's package holds beside its library: its manifest, its README and its
/// licence.
fn rust_files(folder: &Path) -> Result<Files, String> {
    let mut files = Vec::new();
    collect(folder, "", &mut files, &|name| {
        name == tetera_ext_host::package::MANIFEST
            || name.starts_with("README")
            || name.starts_with("LICENSE")
    })?;
    Ok(files)
}

/// What a Python extension's package holds: every file of its folder but its tests and its
/// packages, and, in any folder, what [`collect`] leaves out.
fn python_files(folder: &Path) -> Result<Files, String> {
    let mut files = Vec::new();
    collect(folder, "", &mut files, &|name| {
        !matches!(name, "tests" | "dist") && !name.ends_with(".tetx") && !name.ends_with(".part")
    })?;
    Ok(files)
}

/// Adds the files in `folder` to `files`, under `prefix`: of the folder itself, those that
/// `takes` takes, and every file of the folders it takes. What is hidden, as `.venv` and
/// `.gitignore`, and what Python keeps for itself, `__pycache__`, is left out. A link, or
/// what isn't a file or a folder, is refused, as the server would refuse it in a package.
fn collect(
    folder: &Path,
    prefix: &str,
    files: &mut Files,
    takes: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let failed = |e| at("reading", folder, e);
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(at("packing", &path, "its name isn't UTF-8"));
        };
        if name.starts_with('.') || name == "__pycache__" || !takes(name) {
            continue;
        }
        let inside = format!("{prefix}{name}");
        // A link's own type, not its target's: a junction or a symbolic link is refused.
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_symlink() || is_reparse_point(&path) {
            return Err(at(
                "packing",
                &path,
                "it is a link, which a package can't hold",
            ));
        }
        if kind.is_dir() {
            collect(&path, &format!("{inside}/"), files, &|_| true)?;
        } else if kind.is_file() {
            files.push((inside, read(&path)?));
        } else {
            return Err(at("packing", &path, "it isn't a file or a folder"));
        }
    }
    Ok(())
}

/// Whether `path` is a reparse point, as a junction is, which isn't a symbolic link to
/// [`fs::FileType::is_symlink`].
#[cfg(windows)]
fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const REPARSE_POINT: u32 = 0x400;
    (fs::symlink_metadata(path)).is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
}

/// Whether `path` is a reparse point: none is, off Windows.
#[cfg(not(windows))]
fn is_reparse_point(_: &Path) -> bool {
    false
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| at("reading", path, e))
}

impl Tools {
    /// The library of the Rust extension in `folder`, built by cargo in release: the file of
    /// the extension's own crate that the build made, a `.dll`.
    fn build(&self, folder: &Path) -> Result<PathBuf, String> {
        let manifest = folder.join("Cargo.toml");
        let manifest = std::path::absolute(&manifest).map_err(|e| at("finding", &manifest, e))?;
        // As its messages are matched to it: cargo may write its path otherwise.
        let canonical = fs::canonicalize(&manifest).map_err(|e| at("finding", &manifest, e))?;
        let cargo = match &self.cargo {
            Some(cargo) => cargo.as_os_str().to_owned(),
            None => std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        };
        let mut command = Command::new(&cargo);
        command
            .args([
                "build",
                "--release",
                "--message-format=json-render-diagnostics",
            ])
            .arg("--manifest-path")
            .arg(&manifest)
            .current_dir(folder)
            .stdin(Stdio::null())
            // Its messages go to the terminal; its artifacts, in JSON, come here.
            .stderr(Stdio::inherit());
        let out = (command.output()).map_err(|e| {
            format!(
                "cargo, which builds a Rust extension, doesn't start, as `{}`: {e}",
                cargo.to_string_lossy()
            )
        })?;
        if !out.status.success() {
            return Err("cargo can't build it: its messages say why".into());
        }
        library_of(&String::from_utf8_lossy(&out.stdout), &canonical)
    }

    /// Refuses the Python extension in `folder` if uv says that its lock isn't what its
    /// `pyproject.toml` asks for.
    fn check_lock(&self, folder: &Path) -> Result<(), String> {
        let uv = self.uv()?;
        let out = Command::new(&uv)
            .args(["lock", "--check"])
            .current_dir(folder)
            // An environment that is active is another's, not the extension's.
            .env_remove("VIRTUAL_ENV")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| {
                format!(
                    "uv, which checks a Python extension's lock, doesn't start, as `{}`: {e}",
                    uv.display()
                )
            })?;
        if out.status.success() {
            return Ok(());
        }
        Err(format!(
            "its uv.lock isn't what its pyproject.toml asks for: run `uv lock` in its folder. \
             uv says: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }

    /// uv: the one given, or found as the server finds it.
    fn uv(&self) -> Result<PathBuf, String> {
        if let Some(uv) = &self.uv {
            return Ok(uv.clone());
        }
        let path = std::env::var_os("PATH");
        let home = std::env::var_os("USERPROFILE");
        let given = std::env::var_os("TETERA_UV");
        find_uv(
            given.as_deref(),
            path.as_deref(),
            home.as_deref(),
            Path::is_file,
        )
        .ok_or_else(|| {
            "uv isn't installed, which checks a Python extension's lock: install uv 0.13 or \
                 later (ADR-0030), or give its path in `TETERA_UV`"
                .to_owned()
        })
    }
}

/// The library that cargo's messages, `messages`, say it built for the crate of `manifest`,
/// as canonical: its `.dll`. Refused, saying what to change, if there is none.
fn library_of(messages: &str, manifest: &Path) -> Result<PathBuf, String> {
    let ours = |message: &Value| {
        (message["manifest_path"].as_str())
            .and_then(|path| fs::canonicalize(path).ok())
            .is_some_and(|path| path == manifest)
    };
    (messages.lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(ours)
        .flat_map(|message| message["filenames"].as_array().cloned().unwrap_or_default())
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| (file.extension()).is_some_and(|e| e.eq_ignore_ascii_case("dll")))
        .ok_or_else(|| {
            "it builds no library that the server can load: in Cargo.toml, `[lib]` needs \
             `crate-type = [\"cdylib\"]`"
                .into()
        })
}

/// uv, as the server finds it: `given` in `TETERA_UV`; or `uv.exe` in a folder of `path`; or
/// in `%USERPROFILE%\.local\bin`, `home`'s, where its installer puts it. `is_file` says
/// whether a file is there.
fn find_uv(
    given: Option<&OsStr>,
    path: Option<&OsStr>,
    home: Option<&OsStr>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(given) = given.filter(|g| !g.is_empty()) {
        return Some(PathBuf::from(given));
    }
    let on_path = path.into_iter().flat_map(std::env::split_paths);
    let installed = home.map(|home| Path::new(home).join(".local").join("bin"));
    (on_path.chain(installed))
        .map(|folder| folder.join("uv.exe"))
        .find(|uv| is_file(uv))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uv_is_found_as_the_server_finds_it() {
        let path = std::env::join_paths(["C:\\a", "C:\\b"]).unwrap();
        let home = OsStr::new("C:\\Users\\me");
        let given = OsStr::new("D:\\uv\\uv.exe");
        let only = |there: &'static str| move |p: &Path| p == Path::new(there);
        let found = find_uv(Some(given), Some(&path), Some(home), |_| true);
        assert_eq!(found, Some(PathBuf::from("D:\\uv\\uv.exe")));
        let found = find_uv(None, Some(&path), Some(home), only("C:\\b\\uv.exe"));
        assert_eq!(found, Some(PathBuf::from("C:\\b\\uv.exe")));
        let installed = "C:\\Users\\me\\.local\\bin\\uv.exe";
        let found = find_uv(
            Some(OsStr::new("")),
            Some(&path),
            Some(home),
            only(installed),
        );
        assert_eq!(found, Some(PathBuf::from(installed)));
        assert_eq!(find_uv(None, Some(&path), Some(home), |_| false), None);
    }
}
