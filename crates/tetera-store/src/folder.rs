//! A project's and a dataset's files (ADR-0019), beside the image: each record whole in a
//! file of JSON, replaced at once, so that it holds the old or the new and never part; and
//! each frame's entry and each artifact's record, a line of JSON each, appended in order and
//! synced before the call returns. A line without its newline was cut short as it was
//! written, and isn't one.

use crate::layout::{FORMAT, io, json};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tetera_core::{Error, Result};
use tetera_data_api::{Artifact, Dataset, DatasetSpec, Parts, Project};

/// A project's `project.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ProjectFile {
    /// What this store writes: [`FORMAT`].
    pub(crate) format: u32,
    /// The project.
    pub(crate) project: Project,
}

/// A dataset's `metadata.json`: its record as it was when it was begun, and again when it
/// ended, and what it was begun with. While it is written, its frames and artifacts are in
/// their lines, not here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Metadata {
    /// What this store writes: [`FORMAT`].
    pub(crate) format: u32,
    /// Its record.
    pub(crate) dataset: Dataset,
    /// What it was begun with.
    pub(crate) spec: DatasetSpec,
}

/// An artifact's record, a line of `artifacts.jsonl`: the artifact, and its parts' if it is in
/// parts (ADR-0047). A line of an artifact attached whole is the artifact alone, as before
/// parts, and a reader of [`Artifact`] reads either, letting `parts` through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ArtifactLine {
    /// The artifact.
    #[serde(flatten)]
    pub(crate) artifact: Artifact,
    /// Its parts, if it is in parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parts: Option<PartsLine>,
}

/// An artifact's parts, as its record says them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PartsLine {
    /// The folder they are in, in the dataset's `artifacts`.
    pub(crate) folder: String,
    /// How many there are.
    pub(crate) count: u64,
    /// Their bytes, all told.
    pub(crate) bytes: u64,
}

impl ArtifactLine {
    /// The record of `artifact`, attached whole.
    pub(crate) fn whole(artifact: Artifact) -> Self {
        Self {
            artifact,
            parts: None,
        }
    }

    /// Its line, without its newline.
    pub(crate) fn line(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|e| json(e, "an artifact's record"))
    }

    /// Its parts, as the data API says them, if it is in parts.
    pub(crate) fn parts(&self) -> Option<Parts> {
        let parts = self.parts.as_ref()?;
        let artifact = self.artifact.clone();
        Some(Parts::new(
            artifact,
            &parts.folder,
            parts.count,
            parts.bytes,
        ))
    }

    /// The bytes it holds: its own, and its parts'.
    pub(crate) fn bytes(&self) -> u64 {
        self.artifact.bytes + self.parts.as_ref().map_or(0, |p| p.bytes)
    }
}

/// Any file this store writes whole, read for its format first.
#[derive(Deserialize)]
struct Format {
    format: u32,
}

/// Writes `value` to `path` as JSON, whole: see [`replace`].
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| json(e, path.display()))?;
    replace(path, &bytes)
}

/// Writes `bytes` to `path` at once: to a file beside it, synced, then renamed over it, so
/// that `path` holds the old bytes or the new, never part. A reader of `path` meanwhile reads
/// one or the other.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    let written = (|| {
        let mut file = File::create(&beside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&beside, path)
    })();
    written.map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        io(e, format!("writing {}", path.display()))
    })
}

/// The JSON that this store wrote whole to `path`: refused if it is of a format this store
/// doesn't know, as a newer store's would be.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read(path).map_err(|e| io(e, format!("reading {}", path.display())))?;
    let format: Format = serde_json::from_slice(&text)
        .map_err(|e| json(e, format!("reading {}", path.display())))?;
    if format.format != FORMAT {
        return Err(Error::internal(format!(
            "{} is of format {}, made by a newer Tetera: this one reads format {FORMAT}",
            path.display(),
            format.format
        )));
    }
    serde_json::from_slice(&text).map_err(|e| json(e, format!("reading {}", path.display())))
}

/// A file of lines, each a record in JSON, appended one at a time.
#[derive(Debug)]
pub(crate) struct Lines {
    file: File,
    path: PathBuf,
    /// Its length: where the next line goes.
    len: u64,
}

impl Lines {
    /// The file at `path`, made if it isn't there, to append to after the `len` bytes it
    /// holds.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .and_then(|file| Ok((file.metadata()?.len(), file)));
        let (len, file) = opened.map_err(|e| io(e, format!("opening {}", path.display())))?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
            len,
        })
    }

    /// Its length, in bytes.
    #[cfg(test)]
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// Appends `line`, a record in JSON on one line, and its newline, and syncs them: where
    /// it begins. If that fails, the file is cut back to what it held before.
    pub(crate) fn append(&mut self, line: &str) -> Result<u64> {
        let at = self.len;
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let written = (|| {
            self.file.seek(SeekFrom::Start(at))?;
            self.file.write_all(&bytes)?;
            self.file.sync_data()
        })();
        if let Err(e) = written {
            let _ = self.file.set_len(at);
            return Err(io(e, format!("appending to {}", self.path.display())));
        }
        self.len = at + bytes.len() as u64;
        Ok(at)
    }

    /// Cuts it back to its first `len` bytes, taking away the lines appended after.
    pub(crate) fn cut(&mut self, len: u64) -> Result<()> {
        let cut = self.file.set_len(len).and_then(|()| self.file.sync_data());
        cut.map_err(|e| io(e, format!("cutting {}", self.path.display())))?;
        self.len = len;
        Ok(())
    }
}

/// Where each of the first `n` lines of the file at `path` begins, and where the last of them
/// ends: `n + 1` offsets, or one more than the whole lines it holds if those are fewer. A file
/// that isn't there holds none.
pub(crate) fn offsets(path: &Path, n: u64) -> Result<Vec<u64>> {
    let failed = |e| io(e, format!("reading {}", path.display()));
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![0]),
        Err(e) => return Err(failed(e)),
    };
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut offsets = vec![0];
    let mut at = 0;
    while (offsets.len() as u64) <= n {
        let buffer = reader.fill_buf().map_err(failed)?;
        if buffer.is_empty() {
            break;
        }
        let used = match buffer.iter().position(|&b| b == b'\n') {
            Some(i) => {
                offsets.push(at + i as u64 + 1);
                i + 1
            }
            None => buffer.len(),
        };
        at += used as u64;
        reader.consume(used);
    }
    Ok(offsets)
}

/// The records on lines `from` up to `to` of the file at `path`, whose lines begin at
/// `offsets`, from [`offsets`].
pub(crate) fn read_lines<T: DeserializeOwned>(
    path: &Path,
    offsets: &[u64],
    from: usize,
    to: usize,
) -> Result<Vec<T>> {
    let (Some(&start), Some(&end)) = (offsets.get(from), offsets.get(to)) else {
        return Err(Error::internal(format!(
            "{} holds {} lines, not lines {from} to {to}",
            path.display(),
            offsets.len().saturating_sub(1)
        )));
    };
    let failed = |e| io(e, format!("reading {}", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    file.seek(SeekFrom::Start(start)).map_err(failed)?;
    let length = usize::try_from(end - start).map_err(|_| Error::internal("a line too long"))?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes).map_err(failed)?;
    bytes
        .split(|&b| b == b'\n')
        .take(to - from)
        .map(|line| serde_json::from_slice(line).map_err(|e| json(e, path.display())))
        .collect()
}

/// Reads the file of lines at `path` from its start, giving `each` every whole line's record
/// and its number, until one isn't whole, isn't a `T`, or `each` refuses it: how many it took,
/// and where the last of them ends. A file that isn't there holds none.
pub(crate) fn scan<T: DeserializeOwned>(
    path: &Path,
    mut each: impl FnMut(u64, T) -> bool,
) -> Result<(u64, u64)> {
    let failed = |e| io(e, format!("reading {}", path.display()));
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((0, 0)),
        Err(e) => return Err(failed(e)),
    };
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let (mut taken, mut end) = (0, 0);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line).map_err(failed)?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        let Ok(record) = serde_json::from_slice::<T>(&line[..line.len() - 1]) else {
            break;
        };
        if !each(taken, record) {
            break;
        }
        taken += 1;
        end += read as u64;
    }
    Ok((taken, end))
}

/// Writes `bytes` to a new file at `path`, and syncs it: refused if a file is there, as
/// Windows names it, whatever its case. If that fails, what was written is taken away.
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let synced = file.write_all(bytes).and_then(|()| file.sync_all());
        if synced.is_err() {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
        synced
    })();
    written.map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => Error::invalid_argument(format!(
            "{} is there already: Windows takes its name for another's",
            path.display()
        )),
        _ => io(e, format!("writing {}", path.display())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;
    use proptest::prelude::*;
    use serde_json::{Value, json};

    proptest! {
        /// What recovering a dataset rests on: wherever the service stopped in writing a
        /// line, the lines whole before it are taken, and nothing after.
        #[test]
        fn lines_cut_anywhere_keep_those_whole_before_the_cut(
            values in proptest::collection::vec(any::<u32>(), 0..12),
            cut in any::<proptest::sample::Index>(),
        ) {
            let scratch = Scratch::new();
            let path = scratch.path().join("frames.jsonl");
            let (mut text, mut ends) = (Vec::new(), vec![0u64]);
            for v in &values {
                text.extend_from_slice(format!("{{\"n\":{v}}}\n").as_bytes());
                ends.push(text.len() as u64);
            }
            let at = cut.index(text.len() + 1);
            std::fs::write(&path, &text[..at]).unwrap();
            let whole = ends.iter().rposition(|&e| e <= at as u64).unwrap();
            let (taken, end) = scan(&path, |_, _: Value| true).unwrap();
            prop_assert_eq!(taken as usize, whole);
            prop_assert_eq!(end, ends[whole]);
            let starts = offsets(&path, values.len() as u64).unwrap();
            prop_assert_eq!(&starts[..], &ends[..=whole]);
        }
    }

    #[test]
    fn a_file_replaced_holds_the_old_or_the_new_whole() {
        let scratch = Scratch::new();
        let path = scratch.path().join("metadata.json");
        write_json(&path, &json!({"format": 1, "n": 1})).unwrap();
        write_json(&path, &json!({"format": 1, "n": 2})).unwrap();
        let back: Value = read_json(&path).unwrap();
        assert_eq!(back["n"], 2);
        let names: Vec<_> = std::fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["metadata.json"], "nothing is left beside it");
        // One that can't be put in its place leaves the old, and nothing beside it.
        let blocked = scratch.path().join("blocked.json");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("x"), b"x").unwrap();
        assert!(write_json(&blocked, &json!({"format": 1})).is_err());
        assert!(!scratch.path().join("blocked.json.new").exists());
    }

    #[test]
    fn a_newer_format_is_refused() {
        let scratch = Scratch::new();
        let path = scratch.path().join("project.json");
        std::fs::write(&path, br#"{"format": 2, "project": null}"#).unwrap();
        let refused = read_json::<Value>(&path).unwrap_err().to_string();
        assert!(refused.contains("format 2"), "{refused}");
    }

    #[test]
    fn lines_are_appended_read_back_and_cut() {
        let scratch = Scratch::new();
        let path = scratch.path().join("frames.jsonl");
        let mut lines = Lines::open(&path).unwrap();
        for n in 0..5 {
            lines.append(&json!({"n": n}).to_string()).unwrap();
        }
        let all = offsets(&path, 5).unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(*all.last().unwrap(), lines.len());
        let some: Vec<Value> = read_lines(&path, &all, 1, 3).unwrap();
        assert_eq!(some, [json!({"n": 1}), json!({"n": 2})]);
        assert_eq!(offsets(&path, 2).unwrap(), all[..3]);
        assert_eq!(offsets(&path, 9).unwrap(), all, "no more than it holds");
        lines.cut(all[3]).unwrap();
        assert_eq!(offsets(&path, 9).unwrap(), all[..4]);
        // Opened again, it appends after what it holds.
        let mut again = Lines::open(&path).unwrap();
        assert_eq!(again.append("{\"n\": 9}").unwrap(), all[3]);
        let mut seen = Vec::new();
        let taken = scan(&path, |i, v: Value| {
            seen.push((i, v["n"].as_u64().unwrap()));
            true
        })
        .unwrap();
        assert_eq!(seen, [(0, 0), (1, 1), (2, 2), (3, 9)]);
        assert_eq!(taken, (4, again.len()));
        assert_eq!(offsets(&scratch.path().join("none"), 3).unwrap(), [0]);
        assert_eq!(
            scan(&scratch.path().join("none"), |_, _: Value| true).unwrap(),
            (0, 0)
        );
    }

    #[test]
    fn a_scan_stops_at_a_line_cut_short_or_not_a_record() {
        let scratch = Scratch::new();
        let path = scratch.path().join("frames.jsonl");
        std::fs::write(&path, b"{\"n\":0}\n{\"n\":1}\n{\"n\":2").unwrap();
        let counted = scan(&path, |_, _: Value| true).unwrap();
        assert_eq!(counted, (2, 16), "the last line was cut short");
        std::fs::write(&path, b"{\"n\":0}\nnot json\n{\"n\":2}\n").unwrap();
        assert_eq!(scan(&path, |_, _: Value| true).unwrap(), (1, 8));
        let refused = scan(&path, |i, _: Value| i < 1).unwrap();
        assert_eq!(refused, (1, 8), "nor past one its caller refuses");
        // A line cut short may still be a record, as "34" is of "345": it is not taken.
        std::fs::write(&path, b"1\n2\n34").unwrap();
        assert_eq!(scan(&path, |_, _: u64| true).unwrap(), (2, 4));
    }

    #[test]
    fn an_artifacts_line_says_its_parts_beside_it_and_reads_as_an_artifact() {
        use tetera_core::{Id, UtcTime};
        use tetera_data_api::{ArtifactKind, NewArtifact};
        let new = NewArtifact::new("mosaic.dzi", ArtifactKind::Pyramid, "application/xml");
        let at = UtcTime::from_unix_nanos(1_797_897_600_000_000_000);
        let artifact = Artifact::of(&new, Id::new(), b"<Image/>", at);
        let whole = ArtifactLine::whole(artifact.clone());
        let line = whole.line().unwrap();
        assert_eq!(
            line,
            serde_json::to_string(&artifact).unwrap(),
            "as before parts"
        );
        assert_eq!(serde_json::from_str::<ArtifactLine>(&line).unwrap(), whole);
        assert_eq!((whole.parts(), whole.bytes()), (None, 8));
        let parted = ArtifactLine {
            artifact: artifact.clone(),
            parts: Some(PartsLine {
                folder: "mosaic_files".into(),
                count: 2,
                bytes: 30,
            }),
        };
        let line = parted.line().unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            value["parts"],
            json!({"folder": "mosaic_files", "count": 2, "bytes": 30})
        );
        assert_eq!(value["name"], "mosaic.dzi", "beside the artifact's fields");
        assert_eq!(serde_json::from_str::<ArtifactLine>(&line).unwrap(), parted);
        assert_eq!(serde_json::from_str::<Artifact>(&line).unwrap(), artifact);
        let parts = parted.parts().unwrap();
        assert_eq!(
            (parts.folder.as_str(), parts.count, parts.bytes),
            ("mosaic_files", 2, 30)
        );
        assert_eq!(parted.bytes(), 38);
    }

    #[test]
    fn a_new_file_is_never_written_over() {
        let scratch = Scratch::new();
        let path = scratch.path().join("notes.csv");
        write_new(&path, b"a,b\n").unwrap();
        assert!(write_new(&path, b"other").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"a,b\n");
    }
}
