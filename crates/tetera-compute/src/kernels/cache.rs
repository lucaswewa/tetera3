//! The kernel cache (ADR-0017): what NVRTC compiled, kept under the data root, in
//! `cache\kernels`, so that later starts load it without compiling, and without NVRTC.
//!
//! An entry's name says what it holds, `scale-sm_86-<key>.cubin`, its key a SHA-256 of all
//! that went into the compile: the source, its headers, the options and the target. A change
//! to any of them makes another entry, and old entries stay until the folder is cleared. An
//! entry holds a header, `TTRKRNL1`, the kind of its code and the code's SHA-256, then the
//! code; one whose header or digest is wrong is removed, with a warning, and compiled again.
//! Entries are written to a temporary file first, then renamed into place, so a reader never
//! sees one half written.
//!
//! The cache is code the service runs on the GPU: the data root must be the service's own to
//! write (ADR-0017).

use super::{KernelSource, Target};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tetera_core::digest::{Sha256, hex, sha256};

/// What a key is a digest of, first: a change here makes every entry another.
const FORMAT: &str = "tetera3 kernel cache, format 1";

/// An entry's first bytes.
const MAGIC: &[u8; 8] = b"TTRKRNL1";

/// An entry's header: its magic, the kind of its code, and the code's digest.
const HEADER: usize = MAGIC.len() + 1 + 32;

/// The key of `source` compiled for `target` with `options`: a SHA-256 of each, its length
/// first, so that no two lists of them make the same bytes. NVRTC's version isn't in it, so
/// that a cache filled once works without the toolkit; a cubin runs on any driver that
/// runs CUDA 13.
pub(crate) fn key(source: &KernelSource, target: Target, options: &[String]) -> [u8; 32] {
    let mut digest = Sha256::new();
    let mut field = |bytes: &[u8]| {
        digest.update(&(bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    };
    field(FORMAT.as_bytes());
    field(source.name.as_bytes());
    field(source.source.as_bytes());
    field(&(source.headers.len() as u64).to_le_bytes());
    for header in source.headers {
        field(header.name.as_bytes());
        field(header.source.as_bytes());
    }
    field(&(options.len() as u64).to_le_bytes());
    for option in options {
        field(option.as_bytes());
    }
    field(target.architecture().as_bytes());
    digest.finish()
}

/// The kind of code an entry holds, as its header writes it.
fn kind(target: Target) -> u8 {
    match target {
        Target::Cubin(_) => 1,
        Target::Ptx(_) => 2,
    }
}

/// An entry holding `code`, compiled for `target`.
pub(super) fn pack(target: Target, code: &[u8]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(HEADER + code.len());
    entry.extend_from_slice(MAGIC);
    entry.push(kind(target));
    entry.extend_from_slice(&sha256(code));
    entry.extend_from_slice(code);
    entry
}

/// The code in `entry`, checked to be whole and for `target`, or what is wrong with it.
pub(super) fn unpack(target: Target, entry: &[u8]) -> Result<&[u8], String> {
    if entry.len() < HEADER || &entry[..MAGIC.len()] != MAGIC {
        return Err("it isn't a kernel cache entry of this format".to_owned());
    }
    if entry[MAGIC.len()] != kind(target) {
        return Err(format!("it doesn't hold {}", target.extension()));
    }
    let code = &entry[HEADER..];
    if code.is_empty() {
        return Err("it holds no code".to_owned());
    }
    if sha256(code)[..] != entry[MAGIC.len() + 1..HEADER] {
        return Err("its digest doesn't match its code: it was cut short or changed".to_owned());
    }
    Ok(code)
}

/// A kernel's name as a file's, Windows' reserved characters replaced.
fn file_name(name: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    name.chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect()
}

/// The folder of the kernel cache, and its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelCache {
    folder: PathBuf,
}

impl KernelCache {
    /// The cache in `folder`, made when the first entry is written.
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
        }
    }

    /// Its folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The entry of the kernels `name`, compiled for `target`, under `key`.
    pub(crate) fn path(&self, name: &str, target: Target, key: &[u8; 32]) -> PathBuf {
        let key = hex(&key[..16]);
        let file = format!("{}-{target}-{key}.{}", file_name(name), target.extension());
        self.folder.join(file)
    }

    /// The code of the entry, if it is there and sound. One that isn't sound is removed, with
    /// a warning.
    pub(crate) fn load(&self, name: &str, target: Target, key: &[u8; 32]) -> Option<Vec<u8>> {
        let path = self.path(name, target, key);
        let entry = match fs::read(&path) {
            Ok(entry) => entry,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => {
                tracing::warn!(
                    kernels = name, path = %path.display(), error = %e,
                    "a cached kernel can't be read: compiling it again"
                );
                return None;
            }
        };
        match unpack(target, &entry) {
            Ok(code) => Some(code.to_vec()),
            Err(why) => {
                tracing::warn!(
                    kernels = name, path = %path.display(), problem = %why,
                    "a cached kernel is damaged: removing it, and compiling it again"
                );
                self.remove(name, target, key);
                None
            }
        }
    }

    /// `code` kept as the entry, written whole to a file of its own, then renamed into place.
    pub(crate) fn store(
        &self,
        name: &str,
        target: Target,
        key: &[u8; 32],
        code: &[u8],
    ) -> Result<PathBuf, String> {
        static WRITES: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(&self.folder).map_err(|e| format!("{}: {e}", self.folder.display()))?;
        let path = self.path(name, target, key);
        let n = WRITES.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("{}.{n}.tmp", std::process::id()));
        fs::write(&temporary, pack(target, code))
            .map_err(|e| format!("{}: {e}", temporary.display()))?;
        if let Err(e) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("{}: {e}", path.display()));
        }
        Ok(path)
    }

    /// The entry removed, if it is there.
    pub(crate) fn remove(&self, name: &str, target: Target, key: &[u8; 32]) {
        let path = self.path(name, target, key);
        if let Err(e) = fs::remove_file(&path)
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %e, "a cached kernel can't be removed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernels::Header;

    const SOURCE: KernelSource = KernelSource::new("scale", "extern \"C\" __global__ void f() {}");

    fn options(list: &[&str]) -> Vec<String> {
        list.iter().map(|o| (*o).to_owned()).collect()
    }

    /// A folder of a test's own, emptied first and removed after.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join("tetera-compute-tests")
                .join(format!("cache-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_input_of_a_compile_changes_its_key() {
        let target = Target::Cubin(86);
        const HEADER_A: &[Header] = &[Header {
            name: "a.cuh",
            source: "",
        }];
        const HEADER_B: &[Header] = &[Header {
            name: "a.cuh",
            source: "#define B",
        }];
        let fmad = options(&["--fmad=false"]);
        let base = key(&SOURCE, target, &fmad);
        assert_eq!(base, key(&SOURCE, target, &fmad), "the same twice");
        let changed = [
            key(
                &KernelSource {
                    name: "scale2",
                    ..SOURCE
                },
                target,
                &fmad,
            ),
            key(
                &KernelSource {
                    source: "",
                    ..SOURCE
                },
                target,
                &fmad,
            ),
            key(
                &KernelSource {
                    headers: HEADER_A,
                    ..SOURCE
                },
                target,
                &fmad,
            ),
            key(
                &KernelSource {
                    headers: HEADER_B,
                    ..SOURCE
                },
                target,
                &fmad,
            ),
            key(&SOURCE, target, &options(&[])),
            key(&SOURCE, Target::Cubin(89), &fmad),
            key(&SOURCE, Target::Ptx(86), &fmad),
            key(&SOURCE, target, &options(&["--fmad=true"])),
            key(&SOURCE, target, &options(&["--fmad=", "false"])),
        ];
        for (i, other) in changed.iter().enumerate() {
            assert_ne!(*other, base, "change {i}");
            for (j, another) in changed.iter().enumerate().skip(i + 1) {
                assert_ne!(other, another, "changes {i} and {j}");
            }
        }
    }

    #[test]
    fn an_entry_is_named_by_what_it_holds() {
        let cache = KernelCache::new(Path::new(r"C:\ProgramData\Tetera\cache\kernels"));
        let k = [0xab; 32];
        let path = cache.path("scale", Target::Cubin(86), &k);
        assert_eq!(
            path,
            Path::new(r"C:\ProgramData\Tetera\cache\kernels")
                .join("scale-sm_86-abababababababababababababababab.cubin")
        );
        let ptx = cache.path("a/b:c", Target::Ptx(90), &k);
        assert!(
            ptx.ends_with("a_b_c-compute_90-abababababababababababababababab.ptx"),
            "{ptx:?}"
        );
        assert_eq!(
            cache.folder(),
            Path::new(r"C:\ProgramData\Tetera\cache\kernels")
        );
    }

    #[test]
    fn an_entry_holds_its_code_whole_or_is_refused() {
        let target = Target::Cubin(86);
        let entry = pack(target, b"\x7fELF code");
        assert_eq!(&entry[..8], b"TTRKRNL1");
        assert_eq!(unpack(target, &entry), Ok(&b"\x7fELF code"[..]));
        assert!(
            unpack(Target::Ptx(86), &entry)
                .unwrap_err()
                .contains("doesn't hold ptx")
        );
        let cut = &entry[..entry.len() - 1];
        assert!(
            unpack(target, cut)
                .unwrap_err()
                .contains("digest doesn't match")
        );
        let mut changed = entry.clone();
        changed[HEADER] ^= 1;
        assert!(
            unpack(target, &changed)
                .unwrap_err()
                .contains("digest doesn't match")
        );
        assert!(
            unpack(target, &entry[..HEADER])
                .unwrap_err()
                .contains("no code")
        );
        for short in [
            &b""[..],
            b"TTRKRNL1",
            b"TTRKRNL0 and then some more bytes than a header",
        ] {
            assert!(
                unpack(target, short)
                    .unwrap_err()
                    .contains("isn't a kernel cache entry")
            );
        }
    }

    #[test]
    fn entries_are_stored_read_and_removed() {
        let folder = Folder::new("round-trip");
        let cache = KernelCache::new(&folder.0);
        let (target, k) = (Target::Cubin(86), [7; 32]);
        assert_eq!(
            cache.load("scale", target, &k),
            None,
            "nothing yet, and no folder"
        );
        let path = cache.store("scale", target, &k, b"code").unwrap();
        assert!(path.starts_with(&folder.0));
        assert_eq!(cache.load("scale", target, &k), Some(b"code".to_vec()));
        let path_again = cache.store("scale", target, &k, b"code").unwrap();
        assert_eq!(path_again, path, "written over, whole");
        let files: Vec<_> = fs::read_dir(&folder.0).unwrap().collect();
        assert_eq!(files.len(), 1, "no temporary file left behind");
        fs::write(
            &path,
            b"TTRKRNL1 damaged beyond its header....................",
        )
        .unwrap();
        assert_eq!(cache.load("scale", target, &k), None);
        assert!(!path.exists(), "a damaged entry is removed");
        cache.remove("scale", target, &k);
    }

    #[test]
    fn a_folder_that_cant_be_made_is_an_error_to_warn_of() {
        let folder = Folder::new("in-the-way");
        fs::create_dir_all(folder.0.parent().unwrap()).unwrap();
        fs::write(&folder.0, b"a file where the folder should be").unwrap();
        let cache = KernelCache::new(&folder.0.join("kernels"));
        let err = cache
            .store("scale", Target::Cubin(86), &[1; 32], b"code")
            .unwrap_err();
        assert!(err.contains("kernels"), "{err}");
        assert_eq!(cache.load("scale", Target::Cubin(86), &[1; 32]), None);
        fs::remove_file(&folder.0).unwrap();
    }
}
