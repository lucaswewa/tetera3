//! A `.tetx` package read and checked (ADR-0028).
//!
//! A package is a ZIP with `manifest.toml` at its root. Reading it writes nothing: every guard
//! runs on the ZIP's directory first, then every entry is unpacked, through a limit, to
//! nowhere, so that a package is refused before installing it writes a byte.
//!
//! The guards, in the order they run:
//!
//! - **the ZIP:** one that can be read, from its first byte;
//! - **the directory**, before any entry's data: at most [`Limits::entries`] entries; no two
//!   whose data overlap; each local header agreeing with the directory, and no name given
//!   twice; at most [`Limits::bytes`] unpacked, by what the entries say;
//! - **each entry**, still before its data: its name one Windows makes as it is named
//!   ([`names`](crate::names)); not encrypted; stored or deflated; a file or a folder, never a
//!   link or a reparse point; within [`Limits::ratio`] of its packed size;
//! - **the names together:** no two the same, as Windows compares them; no file where another
//!   entry needs a folder;
//! - **the manifest:** at most [`MAX_MANIFEST`] bytes, UTF-8 and sound ([`Manifest::parse`]),
//!   and every file its code needs in the package;
//! - **the data:** each entry unpacked to exactly the bytes it says, its checksum right;
//! - **the platform:** a Rust library a DLL for x86-64 ([`platform`](crate::platform)).
//!
//! A name is read with its backslashes as `/`, as Windows reads it: Windows PowerShell 5.1's
//! `Compress-Archive` writes them.

use crate::manifest::{Code, Manifest};
use crate::names;
use crate::platform::{self, HEAD};
use crate::refusal::{Guard, Refusal};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Slot;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use tetera_ext_api::core::digest::{self, Sha256};
use tetera_ext_api::core::{Error, Result};
use zip::read::{ArchiveOffset, Config};
use zip::{CompressionMethod, ZipArchive};

/// The manifest's name, at the package's root.
pub const MANIFEST: &str = "manifest.toml";

/// The largest manifest, in bytes.
pub const MAX_MANIFEST: u64 = 1 << 20;

/// What a package may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Its entries, files and folders.
    pub entries: usize,
    /// Its bytes, unpacked, by what its entries say.
    pub bytes: u64,
    /// The most times its packed size an entry may unpack to, once it unpacks past
    /// [`Limits::ratio_past`].
    pub ratio: u64,
    /// The size an entry may unpack to whatever its ratio.
    pub ratio_past: u64,
}

impl Default for Limits {
    /// 10,000 entries and 4 GiB; an entry past 1 MiB at most 100 times its packed size.
    fn default() -> Self {
        Self {
            entries: 10_000,
            bytes: 4 << 30,
            ratio: 100,
            ratio_past: 1 << 20,
        }
    }
}

/// An entry of a package, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its path in the package, `/`-separated, without a folder's trailing `/`: as Windows
    /// reads it, with its backslashes as `/`.
    pub name: String,
    /// Its bytes, unpacked.
    pub size: u64,
    /// Whether it is a folder.
    pub folder: bool,
}

/// A package, read and checked: its manifest, its entries and its SHA-256.
#[derive(Debug, Clone)]
pub struct Package {
    manifest: Manifest,
    entries: Vec<Entry>,
    sha256: [u8; 32],
}

impl Package {
    /// Reads and checks a package, within the default [`Limits`].
    pub fn read<R: Read + Seek>(source: R) -> std::result::Result<Self, Refusal> {
        Self::read_with(source, Limits::default())
    }

    /// Reads and checks a package within `limits`: refused by the first guard it breaks.
    pub fn read_with<R: Read + Seek>(
        mut source: R,
        limits: Limits,
    ) -> std::result::Result<Self, Refusal> {
        let sha256 = hash(&mut source)?;
        let mut zip = open(source)?;
        let entries = directory(&mut zip, limits)?;
        let manifest = manifest(&mut zip, &entries)?;
        for path in manifest.code.paths() {
            if file(&entries, path).is_none() {
                return Err(Refusal::new(
                    Guard::Missing,
                    format!("the manifest needs `{path}`, which isn't in the package"),
                ));
            }
        }
        let library = match &manifest.code {
            Code::Rust { library } => file(&entries, library).map(|at| (at, library.as_str())),
            Code::Python { .. } => None,
        };
        let mut head = Head::default();
        for (index, entry) in entries.iter().enumerate() {
            if library.is_some_and(|(at, _)| at == index) {
                unpack(&mut zip, index, entry, &mut head)?;
            } else {
                unpack(&mut zip, index, entry, &mut io::sink())?;
            }
        }
        if let Some((_, library)) = library {
            platform::check(library, &head.0)?;
        }
        Ok(Self {
            manifest,
            entries,
            sha256,
        })
    }

    /// Its manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Its entries, in the ZIP's order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Its bytes, unpacked.
    pub fn unpacked(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum()
    }

    /// The SHA-256 of the package's bytes: the same package is the same, wherever it comes
    /// from.
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    /// The same, in lower-case hex.
    pub fn sha256_hex(&self) -> String {
        digest::hex(&self.sha256)
    }

    /// Unpacks the package into the folder `into`, which mustn't exist yet: `source` is read
    /// again, and must hold the same bytes, by their SHA-256. Each entry is written as it was
    /// checked, through the same limit, and each file is made new, never one already there. A
    /// failure leaves `into` part-written, for the caller to remove.
    pub fn unpack<R: Read + Seek>(&self, source: R, into: &Path) -> Result<()> {
        self.unpack_with(source, into, &mut |_| Ok(()))
    }

    /// The same, `before` told of each entry first, and able to stop the unpacking: for the
    /// tests' faults.
    pub(crate) fn unpack_with<R: Read + Seek>(
        &self,
        mut source: R,
        into: &Path,
        before: &mut dyn FnMut(&Entry) -> Result<()>,
    ) -> Result<()> {
        if hash(&mut source)? != self.sha256 {
            return Err(Error::invalid_argument(
                "the package changed after it was read",
            ));
        }
        let mut zip = open(source)?;
        let failed = |path: &Path, e: io::Error| {
            Error::internal(format!("{} can't be written: {e}", path.display()))
        };
        fs::create_dir(into).map_err(|e| failed(into, e))?;
        for (index, entry) in self.entries.iter().enumerate() {
            before(entry)?;
            let path = names::local(into, &entry.name);
            if entry.folder {
                fs::create_dir_all(&path).map_err(|e| failed(&path, e))?;
                continue;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
            }
            let mut file = File::create_new(&path).map_err(|e| failed(&path, e))?;
            unpack(&mut zip, index, entry, &mut file)?;
            file.sync_all().map_err(|e| failed(&path, e))?;
        }
        Ok(())
    }
}

/// The package's ZIP, read from its first byte: nothing before it, as a self-extracting
/// program has.
fn open<R: Read + Seek>(source: R) -> std::result::Result<ZipArchive<R>, Refusal> {
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    ZipArchive::with_config(config, source).map_err(|e| {
        Refusal::new(
            Guard::Zip,
            format!("the package isn't a ZIP that can be read from its first byte: {e}"),
        )
    })
}

/// The SHA-256 of everything `source` holds, read from its start, which it is left at.
fn hash<R: Read + Seek>(source: &mut R) -> std::result::Result<[u8; 32], Refusal> {
    let io = |e: io::Error| Refusal::new(Guard::Io, format!("the package can't be read: {e}"));
    source.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let n = source.read(&mut buffer).map_err(io)?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    source.seek(SeekFrom::Start(0)).map_err(io)?;
    Ok(sha.finish())
}

/// What a Unix mode says an entry is.
const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;

/// Windows' attribute of a reparse point, a junction's or a symbolic link's, in the low half
/// of an entry's external attributes, where Windows' tools put a file's attributes.
const REPARSE_POINT: u32 = 0x400;

/// What `zip` says, in its header check, of a name given twice: the reader matches it to name
/// the [`Guard::Duplicate`] guard.
const ZIP_DUPLICATE: &str = "duplicate file names";

/// The directory's guards, then each entry's and the names': no entry's data is read but
/// its local header.
fn directory<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    limits: Limits,
) -> std::result::Result<Vec<Entry>, Refusal> {
    if zip.len() > limits.entries {
        return Err(Refusal::new(
            Guard::Entries,
            format!(
                "the package has {} entries, more than {}",
                zip.len(),
                limits.entries
            ),
        ));
    }
    let unreadable = |e: &dyn std::fmt::Display| {
        Refusal::new(Guard::Zip, format!("an entry can't be read: {e}"))
    };
    if zip.has_overlapping_entries().map_err(|e| unreadable(&e))? {
        return Err(Refusal::new(
            Guard::Ratio,
            "two entries overlap, as a ZIP bomb's that reuses its data do",
        ));
    }
    if let Err(e) = zip.validate_header_consistency() {
        if e.to_string().contains(ZIP_DUPLICATE) {
            return Err(Refusal::new(
                Guard::Duplicate,
                "two entries have the same name",
            ));
        }
        return Err(Refusal::new(
            Guard::Zip,
            format!("an entry's local header disagrees with the package's directory: {e}"),
        ));
    }
    let mut total = 0_u64;
    for index in 0..zip.len() {
        let data = zip.by_index_data(index).map_err(|e| unreadable(&e))?;
        total = total.saturating_add(data.size());
    }
    if total > limits.bytes {
        return Err(Refusal::new(
            Guard::Size,
            format!(
                "the package unpacks to more than {} bytes, by what its entries say",
                limits.bytes
            ),
        ));
    }
    let mut entries = Vec::with_capacity(zip.len());
    let mut raws = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let data = zip.by_index_data(index).map_err(|e| unreadable(&e))?;
        let Ok(raw) = std::str::from_utf8(data.name_raw()) else {
            return Err(Refusal::new(
                Guard::Name,
                format!("entry {index}'s name isn't UTF-8"),
            ));
        };
        let (stem, folder) = match raw.strip_suffix(['/', '\\']) {
            Some(stem) => (stem, true),
            None => (raw, false),
        };
        let name = names::check(stem)?;
        let refuse = |guard, why: String| Err(Refusal::new(guard, format!("`{raw}` {why}")));
        if data.encrypted() {
            return refuse(Guard::Encrypted, "is encrypted".into());
        }
        match data.compression() {
            CompressionMethod::Stored | CompressionMethod::Deflated => {}
            other => {
                return refuse(
                    Guard::Method,
                    format!("is compressed by {other}: only stored and deflated are read"),
                );
            }
        }
        match data.unix_mode().map(|mode| mode & S_IFMT) {
            None | Some(0 | S_IFREG | S_IFDIR) => {}
            Some(S_IFLNK) => return refuse(Guard::Link, "is a symbolic link".into()),
            Some(kind) => {
                return refuse(
                    Guard::Link,
                    format!("is neither a file nor a folder (mode {kind:o})"),
                );
            }
        }
        if data.external_attributes() & REPARSE_POINT != 0 {
            return refuse(
                Guard::Link,
                "is a reparse point, as a junction or a symbolic link is on Windows".into(),
            );
        }
        let (size, packed) = (data.size(), data.compressed_size());
        if size > limits.ratio_past && size > packed.saturating_mul(limits.ratio) {
            return refuse(
                Guard::Ratio,
                format!(
                    "unpacks to {size} bytes from {packed}, more than {} times as many",
                    limits.ratio
                ),
            );
        }
        entries.push(Entry { name, size, folder });
        raws.push(raw.to_owned());
    }
    together(&entries, &raws)?;
    Ok(entries)
}

/// The names together, as Windows compares them: no two entries the same, whatever their
/// case or separators; no two folders that differ by case alone, whether entries or the
/// folders entries are in; and no file where another entry needs a folder.
fn together(entries: &[Entry], raws: &[String]) -> std::result::Result<(), Refusal> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if let Some(&other) = seen.get(&names::fold(&entry.name)) {
            return Err(Refusal::new(
                Guard::Duplicate,
                format!(
                    "`{}` and `{}` are the same name on Windows, which ignores case",
                    raws[other], raws[index]
                ),
            ));
        }
        seen.insert(names::fold(&entry.name), index);
    }
    let files: BTreeMap<String, &str> = entries
        .iter()
        .filter(|e| !e.folder)
        .map(|e| (names::fold(&e.name), e.name.as_str()))
        .collect();
    let mut folders: BTreeMap<String, &str> = entries
        .iter()
        .filter(|e| e.folder)
        .map(|e| (names::fold(&e.name), e.name.as_str()))
        .collect();
    for entry in entries {
        for (at, _) in entry.name.match_indices('/') {
            let folder = &entry.name[..at];
            let folded = names::fold(folder);
            if files.contains_key(&folded) {
                return Err(Refusal::new(
                    Guard::Duplicate,
                    format!(
                        "`{}` needs `{folder}` to be a folder, and it is a file",
                        entry.name
                    ),
                ));
            }
            match folders.entry(folded) {
                Slot::Vacant(slot) => {
                    slot.insert(folder);
                }
                Slot::Occupied(slot) if *slot.get() != folder => {
                    return Err(Refusal::new(
                        Guard::Duplicate,
                        format!(
                            "`{}` and `{folder}` are the same folder on Windows, and differ only \
                             in case",
                            slot.get()
                        ),
                    ));
                }
                Slot::Occupied(_) => {}
            }
        }
    }
    Ok(())
}

/// Where the file `name` is among the entries, its name matched as Windows matches names.
fn file(entries: &[Entry], name: &str) -> Option<usize> {
    let folded = names::fold(name);
    entries
        .iter()
        .position(|e| !e.folder && names::fold(&e.name) == folded)
}

/// The manifest, unpacked through its limit and read.
fn manifest<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    entries: &[Entry],
) -> std::result::Result<Manifest, Refusal> {
    let Some(index) = file(entries, MANIFEST) else {
        return Err(Refusal::new(
            Guard::Manifest,
            format!("the package has no `{MANIFEST}` at its root"),
        ));
    };
    let entry = &entries[index];
    if entry.size > MAX_MANIFEST {
        return Err(Refusal::new(
            Guard::Manifest,
            format!(
                "the manifest is {} bytes, more than {MAX_MANIFEST}",
                entry.size
            ),
        ));
    }
    let mut text = Vec::new();
    unpack(zip, index, entry, &mut text)?;
    let text = String::from_utf8(text)
        .map_err(|_| Refusal::new(Guard::Manifest, "the manifest isn't UTF-8"))?;
    Manifest::parse(&text)
}

/// Unpacks an entry into `out`, to exactly the bytes it says, its checksum checked.
fn unpack<R: Read + Seek, W: Write>(
    zip: &mut ZipArchive<R>,
    index: usize,
    entry: &Entry,
    out: &mut W,
) -> std::result::Result<(), Refusal> {
    let file = zip.by_index(index).map_err(|e| corrupt(entry, &e))?;
    copy_exactly(file, entry, out)
}

/// What `zip` says when an entry gives a byte past its declared size: it stops it there.
const ZIP_OVERRUN: &str = "larger than its declared uncompressed size";

fn corrupt(entry: &Entry, e: &dyn std::fmt::Display) -> Refusal {
    Refusal::new(
        Guard::Checksum,
        format!(
            "`{}` fails its checksum or doesn't inflate: {e}",
            entry.name
        ),
    )
}

fn overrun(entry: &Entry) -> Refusal {
    Refusal::new(
        Guard::Overrun,
        format!(
            "`{}` unpacks to more than the {} bytes it says",
            entry.name, entry.size
        ),
    )
}

/// Copies what `reader` unpacks into `out`, refusing it unless it is exactly the bytes the
/// entry says. `zip` stops an overrun itself, at its first byte past the size, and the limit
/// here holds whatever the reader.
pub(crate) fn copy_exactly<R: Read, W: Write>(
    reader: R,
    entry: &Entry,
    out: &mut W,
) -> std::result::Result<(), Refusal> {
    // One byte past what it says, to see it overrun.
    let n = io::copy(&mut reader.take(entry.size.saturating_add(1)), out).map_err(|e| {
        if e.to_string().contains(ZIP_OVERRUN) {
            overrun(entry)
        } else {
            corrupt(entry, &e)
        }
    })?;
    if n > entry.size {
        return Err(overrun(entry));
    }
    if n < entry.size {
        return Err(Refusal::new(
            Guard::Checksum,
            format!(
                "`{}` unpacks to {n} bytes, not the {} it says",
                entry.name, entry.size
            ),
        ));
    }
    Ok(())
}

/// The first bytes written to it, enough for a library's headers; the rest let through.
#[derive(Default)]
struct Head(Vec<u8>);

impl Write for Head {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let room = HEAD.saturating_sub(self.0.len());
        self.0.extend_from_slice(&bytes[..room.min(bytes.len())]);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
