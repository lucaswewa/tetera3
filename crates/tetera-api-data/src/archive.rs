//! A dataset as a ZIP: written as it is sent, each file stored as it is, as microscope's
//! gallery stored its captures' ZIPs, so that it costs no more than reading the dataset.
//!
//! What it holds, read back through the data API, whatever the store:
//!
//! - `metadata.json`: the dataset, what it was begun with, each frame's record and its
//!   artifacts ([`Metadata`]);
//! - `README.txt`: what the archive holds, for people;
//! - `frames/000000.raw`, …: each frame's pixels, by its number, as `dataset.shape` says:
//!   row after row, with nothing between them and no header, 16-bit samples little-endian;
//! - `artifacts/<name>`: each artifact, as it was attached: one in parts, its own bytes, and
//!   after it each of its parts, at `artifacts/<part's name>`, in the order they were written
//!   (ADR-0047), such as a deep-zoom image's `artifacts/mosaic_files/12/3_4.jpeg`.
//!
//! **The same bytes for the same dataset.** Each file is stored as it is, in the same order,
//! with the time of what it holds: a frame's its exposure's, an artifact's and its parts' the
//! artifact's, `metadata.json`'s and `README.txt`'s the dataset's end, or its beginning while
//! it is written.
//!
//! **Sent as it is written.** A thread writes it a chunk at a time, and waits while the
//! chunks already written wait to be sent, so a slow download holds no more than a few
//! chunks and the frame being written. A download that stops ends the thread at its next
//! chunk. One the store can't finish ends without the archive's end, so it can't be taken
//! for a whole one: the archive ends only once everything in it was written.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use teta_wot::http::axum::body::{Body, Bytes};
use tetera_core::{Result, UtcTime};
use tetera_data_api::{Artifact, Dataset, DatasetReader, DatasetSpec, FrameEntry, Parts};
use tokio::sync::mpsc;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZIP64_BYTES_THR, ZipWriter};

/// The archive's format, as its `metadata.json` says it: 1.
pub const FORMAT: u32 = 1;

/// How much is sent at once: 256 KiB.
const CHUNK: usize = 256 * 1024;

/// How many chunks may wait to be sent before the thread writing them waits.
const WAITING: usize = 4;

/// How many of an artifact's parts' records are read at once, as they are written.
const PAGE: usize = 1024;

/// A dataset's records, as the archive's `metadata.json` holds them, and the `metadata`
/// route gives them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Metadata {
    /// Its format: [`FORMAT`].
    pub format: u32,
    /// The dataset, as the store has it.
    pub dataset: Dataset,
    /// What it was begun with.
    pub spec: DatasetSpec,
    /// Each frame's number, own metadata and record, in order.
    pub frames: Vec<FrameEntry>,
    /// Its artifacts, in the order they were attached.
    pub artifacts: Vec<Artifact>,
    /// Its artifacts in parts, in the order they finished, each with its parts' folder, count
    /// and bytes (ADR-0047): none for a dataset without, as one written before parts reads.
    #[serde(default)]
    pub parts: Vec<Parts>,
}

impl Metadata {
    /// The records of the dataset `reader` reads, as it was when it was opened.
    pub(crate) fn of(reader: &dyn DatasetReader) -> Result<Self> {
        let dataset = reader.dataset().clone();
        let count = usize::try_from(dataset.frames).unwrap_or(usize::MAX);
        let frames = match count {
            0 => Vec::new(),
            count => reader.frames(0, count)?,
        };
        Ok(Self {
            format: FORMAT,
            spec: reader.spec().clone(),
            artifacts: reader.artifacts()?,
            parts: reader.parts()?,
            frames,
            dataset,
        })
    }
}

/// A dataset, to send as a ZIP.
pub(crate) struct Archive {
    reader: Box<dyn DatasetReader>,
    metadata: Metadata,
}

impl Archive {
    /// The dataset `reader` reads, as it was when it was opened.
    pub(crate) fn new(reader: Box<dyn DatasetReader>) -> Result<Self> {
        let metadata = Metadata::of(reader.as_ref())?;
        Ok(Self { reader, metadata })
    }

    /// The dataset.
    pub(crate) fn dataset(&self) -> &Dataset {
        &self.metadata.dataset
    }

    /// The archive, as an answer's body: written in a thread of its own as it is sent.
    pub(crate) fn body(self) -> Body {
        let (send, sent) = mpsc::channel(WAITING);
        let chunks = Chunks {
            send: send.clone(),
            chunk: Vec::with_capacity(CHUNK),
        };
        tokio::task::spawn_blocking(move || {
            let id = self.dataset().id;
            match self.write(chunks).and_then(|mut chunks| chunks.flush()) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
                    tracing::debug!("dataset {id}'s ZIP wasn't all sent: its download stopped");
                }
                Err(e) => {
                    tracing::warn!("dataset {id}'s ZIP was stopped: {e}");
                    let _ = send.blocking_send(Err(e));
                }
            }
        });
        Body::from_stream(Sent(sent))
    }

    /// Writes the archive to `out`, and gives it back: the first error otherwise, after
    /// which `out` is given nothing more, so that what it was given has no end.
    pub(crate) fn write<W: Write>(&self, out: W) -> io::Result<W> {
        let open = Arc::new(AtomicBool::new(true));
        let gate = Gate {
            out,
            open: open.clone(),
        };
        let mut zip = ZipWriter::new_stream(gate);
        if let Err(e) = self.entries(&mut zip) {
            // Shut before the writer drops, which ends the archive, so that its end is lost.
            open.store(false, Ordering::Release);
            return Err(e);
        }
        let gate = zip.finish().map_err(io::Error::from)?.into_inner();
        Ok(gate.out)
    }

    /// Writes each file of the archive to `zip`.
    fn entries<W: Write + io::Seek>(&self, zip: &mut ZipWriter<W>) -> io::Result<()> {
        let dataset = self.dataset();
        let made = dataset.finished.unwrap_or(dataset.created);
        let metadata = serde_json::to_vec_pretty(&self.metadata)?;
        zip.start_file("metadata.json", options(metadata.len(), made))?;
        zip.write_all(&metadata)?;
        let readme = self.readme();
        zip.start_file("README.txt", options(readme.len(), made))?;
        zip.write_all(readme.as_bytes())?;
        for frame in &self.metadata.frames {
            let pixels = self.reader.pixels(frame.index).map_err(io::Error::other)?;
            let at = frame.meta.exposure_start.utc;
            zip.start_file(frame_file(frame.index), options(pixels.len(), at))?;
            zip.write_all(&pixels)?;
        }
        for artifact in &self.metadata.artifacts {
            let bytes = (self.reader.artifact_bytes(artifact.id)).map_err(io::Error::other)?;
            let name = format!("artifacts/{}", artifact.name);
            zip.start_file(name, options(bytes.len(), artifact.created))?;
            zip.write_all(&bytes)?;
            let parts = self.metadata.parts.iter();
            if let Some(parts) = parts.clone().find(|p| p.artifact.id == artifact.id) {
                self.parts(zip, parts)?;
            }
        }
        Ok(())
    }

    /// Writes each part of `parts`' artifact to `zip`, in the order written, at its name in
    /// `artifacts/`, with its artifact's time. Refused if the store holds fewer than counted.
    fn parts<W: Write + io::Seek>(&self, zip: &mut ZipWriter<W>, parts: &Parts) -> io::Result<()> {
        let (id, at) = (parts.artifact.id, parts.artifact.created);
        let mut from = 0;
        while from < parts.count {
            let page = self.reader.artifact_parts(id, from, PAGE);
            let page = page.map_err(io::Error::other)?;
            if page.is_empty() {
                return Err(io::Error::other(format!(
                    "artifact {:?} of dataset {} has {} parts, but its store gives only {from}",
                    parts.artifact.name, parts.artifact.dataset, parts.count
                )));
            }
            for part in &page {
                let bytes = self.reader.artifact_part(id, &part.name);
                let bytes = bytes.map_err(io::Error::other)?;
                zip.start_file(format!("artifacts/{}", part.name), options(bytes.len(), at))?;
                zip.write_all(&bytes)?;
            }
            from += page.len() as u64;
        }
        Ok(())
    }

    /// What the archive holds, for people.
    fn readme(&self) -> String {
        let dataset = self.dataset();
        let frames = match dataset.frames {
            1 => "1 frame".to_owned(),
            n => format!("{n} frames"),
        };
        let mut readme = format!(
            "{}\r\n\r\nA {} of {frames}: dataset {}, as Tetera kept it, made {}.\r\n\r\n",
            dataset.name,
            dataset.kind.name(),
            dataset.id,
            dataset.created
        );
        let _ = write!(
            readme,
            "metadata.json  the dataset, what it was begun with, each frame's record and its\r\n\
             \x20              artifacts, as JSON\r\n\
             frames/        each frame's pixels, by its number, as `dataset.shape` in\r\n\
             \x20              metadata.json says: row after row, with nothing between them\r\n\
             \x20              and no header, 16-bit samples little-endian\r\n\
             artifacts/     the files kept with it, such as its thumbnail, by name\r\n"
        );
        for parts in &self.metadata.parts {
            let _ = write!(
                readme,
                "artifacts/{}/  the {} parts of {}, at their names\r\n",
                parts.folder, parts.count, parts.artifact.name
            );
        }
        readme
    }
}

/// Where frame `index`'s pixels are in the archive.
fn frame_file(index: u64) -> String {
    format!("frames/{index:06}.raw")
}

/// How a file of `bytes` bytes, last changed `at`, is stored: as it is, and in ZIP64 if it
/// is that large.
fn options(bytes: usize, at: UtcTime) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip_time(at))
        .large_file(bytes as u64 >= ZIP64_BYTES_THR)
}

/// `at` as a ZIP's time, in UTC, to the 2 s it keeps: the ZIP's earliest, 1980, for a time
/// it can't hold.
fn zip_time(at: UtcTime) -> DateTime {
    let shown = at.to_string();
    let part = |from: usize, to: usize| shown.get(from..to)?.parse::<u16>().ok();
    let time = || {
        let small = |from, to| u8::try_from(part(from, to)?).ok();
        let (year, month, day) = (part(0, 4)?, small(5, 7)?, small(8, 10)?);
        let (hour, minute, second) = (small(11, 13)?, small(14, 16)?, small(17, 19)?);
        DateTime::from_date_and_time(year, month, day, hour, minute, second).ok()
    };
    time().unwrap_or_default()
}

/// A writer that passes on what it is given until it is shut, or its writer fails, and then
/// takes everything and passes on nothing. A write interrupted, which is to be tried again,
/// doesn't shut it.
struct Gate<W> {
    out: W,
    open: Arc<AtomicBool>,
}

impl<W: Write> Write for Gate<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.open.load(Ordering::Acquire) {
            return Ok(buf.len());
        }
        self.out.write(buf).inspect_err(|e| {
            if e.kind() != io::ErrorKind::Interrupted {
                self.open.store(false, Ordering::Release);
            }
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.open.load(Ordering::Acquire) {
            return Ok(());
        }
        self.out.flush().inspect_err(|e| {
            if e.kind() != io::ErrorKind::Interrupted {
                self.open.store(false, Ordering::Release);
            }
        })
    }
}

/// A writer that sends what it is given a chunk at a time: [`io::ErrorKind::BrokenPipe`]
/// once no one is left to take it.
struct Chunks {
    send: mpsc::Sender<io::Result<Bytes>>,
    chunk: Vec<u8>,
}

impl Chunks {
    /// Sends the chunk, waiting while those already sent wait.
    fn send(&mut self) -> io::Result<()> {
        let chunk = std::mem::replace(&mut self.chunk, Vec::with_capacity(CHUNK));
        (self.send.blocking_send(Ok(Bytes::from(chunk))))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the download stopped"))
    }
}

impl Write for Chunks {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let taken = buf.len().min(CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&buf[..taken]);
        if self.chunk.len() == CHUNK {
            self.send()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.chunk.is_empty() {
            return Ok(());
        }
        self.send()
    }
}

/// The chunks the archive's thread sends, as an answer's body.
struct Sent(mpsc::Receiver<io::Result<Bytes>>);

impl futures_core::Stream for Sent {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_core::Stream;
    use std::io::{Cursor, Read};
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    use tetera_core::{Clock, Error, Id, PixelFormat, SystemClock};
    use tetera_data_api::contract::{ORIGIN, frame, record, shape};
    use tetera_data_api::{
        ArtifactKind, DatasetKind, FrameShape, MemoryStore, NewArtifact, Place, Store,
    };
    use tetera_ext_api::core::ManualClock;

    /// How long a test waits for what it expects, in real time, before it fails: a safety
    /// net, never a measure.
    const NET: Duration = Duration::from_secs(10);

    /// Waits until `what` holds, polling on the system's clock, which measures the net too:
    /// a panic naming `waiting_for` past it.
    fn until(waiting_for: &str, what: impl Fn() -> bool) {
        let clock = SystemClock::new();
        let give_up = clock.now().saturating_add(NET);
        while !what() {
            assert!(clock.now() < give_up, "{waiting_for}");
            std::thread::yield_now();
        }
    }

    /// The end of a ZIP's central directory, which only a whole archive has.
    const END: &[u8] = b"PK\x05\x06";

    /// A burst of 3 frames, with a thumbnail and a table, in a store in memory.
    fn burst() -> (Arc<MemoryStore>, Id<Dataset>) {
        let store = Arc::new(MemoryStore::new(Arc::new(ManualClock::new(ORIGIN))));
        let project = store.ensure_project("Slides").unwrap().id;
        let spec = DatasetSpec::new("Niere ä", DatasetKind::Burst).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        for n in 0..3 {
            writer
                .write(&frame(shape(), n), record(Place::burst(n)))
                .unwrap();
        }
        writer
            .attach(NewArtifact::thumbnail_jpeg(), b"jpeg")
            .unwrap();
        let table = NewArtifact::new("Zellkerne.csv", ArtifactKind::Table, "text/csv");
        writer.attach(table, b"x,y\n1,2\n").unwrap();
        (store.clone(), writer.finish().unwrap().id)
    }

    /// The file `name` in the archive `zip`.
    fn file(zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
        let mut file = zip.by_name(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn a_dataset_is_its_metadata_its_frames_and_its_artifacts_stored_as_they_are() {
        let (store, id) = burst();
        let archive = Archive::new(store.read(id).unwrap()).unwrap();
        let written = archive.write(Vec::new()).unwrap();
        assert!(written.windows(END.len()).any(|w| w == END));
        let mut zip = zip::ZipArchive::new(Cursor::new(written)).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|n| zip.by_index(n).unwrap().name().unwrap().into_owned())
            .collect();
        let all = [
            "metadata.json",
            "README.txt",
            "frames/000000.raw",
            "frames/000001.raw",
            "frames/000002.raw",
            "artifacts/thumbnail.jpg",
            "artifacts/Zellkerne.csv",
        ];
        assert_eq!(names, all);
        for n in 0..3 {
            let stored = zip.by_index(2 + n).unwrap().compression();
            assert_eq!(stored, CompressionMethod::Stored);
        }
        let metadata: Metadata = serde_json::from_slice(&file(&mut zip, "metadata.json")).unwrap();
        assert_eq!(
            metadata,
            Metadata::of(store.read(id).unwrap().as_ref()).unwrap()
        );
        assert_eq!((metadata.format, metadata.frames.len()), (FORMAT, 3));
        let reader = store.read(id).unwrap();
        for n in 0..3 {
            let pixels = file(&mut zip, &frame_file(n));
            assert_eq!(pixels, reader.pixels(n).unwrap(), "frame {n}");
            assert_eq!(pixels.len(), shape().bytes());
        }
        assert_eq!(file(&mut zip, "artifacts/Zellkerne.csv"), b"x,y\n1,2\n");
        let readme = String::from_utf8(file(&mut zip, "README.txt")).unwrap();
        assert!(
            readme.starts_with("Niere ä\r\n") && readme.contains("3 frames"),
            "{readme}"
        );
    }

    /// A writer that fails at the write that would take it past `room` bytes, as a download
    /// stops, and then takes everything again, as a download never does: so that whatever it
    /// is given after it fails shows.
    struct Stops {
        written: Vec<u8>,
        room: usize,
        failed: bool,
    }

    impl Write for Stops {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.failed && self.written.len() + buf.len() > self.room {
                self.failed = true;
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "it stopped"));
            }
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_download_that_stops_stops_the_archive_which_has_no_end() {
        let (store, id) = burst();
        let archive = Archive::new(store.read(id).unwrap()).unwrap();
        let whole = archive.write(Vec::new()).unwrap().len();
        // Each time a little further, up to the archive's end itself.
        for room in [0, 100, whole / 2, whole - 30, whole - 1] {
            let mut out = Stops {
                written: Vec::new(),
                room,
                failed: false,
            };
            let Err(stopped) = archive.write(&mut out) else {
                panic!("{room}: it was all written");
            };
            assert_eq!(stopped.kind(), io::ErrorKind::BrokenPipe, "{room}");
            assert!(out.written.len() <= room, "{room}: it went on");
            let ended = out.written.windows(END.len()).any(|w| w == END);
            assert!(!ended || room == whole - 1, "{room}: it ended");
        }
    }

    /// A writer whose first write is interrupted, to be tried again.
    struct Interrupted {
        written: Vec<u8>,
        once: bool,
    }

    impl Write for Interrupted {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.once {
                self.once = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_write_interrupted_is_tried_again_and_the_archive_is_whole() {
        let (store, id) = burst();
        let archive = Archive::new(store.read(id).unwrap()).unwrap();
        let whole = archive.write(Vec::new()).unwrap();
        let out = Interrupted {
            written: Vec::new(),
            once: false,
        };
        let out = archive.write(out).unwrap();
        assert!(out.once);
        assert_eq!(out.written, whole);
    }

    /// A reader that can't read frame 1, as when its dataset is lost while it is sent.
    struct Fails(Box<dyn DatasetReader>);

    impl DatasetReader for Fails {
        fn dataset(&self) -> &Dataset {
            self.0.dataset()
        }

        fn spec(&self) -> &DatasetSpec {
            self.0.spec()
        }

        fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
            self.0.frames(from, count)
        }

        fn pixels(&self, index: u64) -> Result<Vec<u8>> {
            match index {
                1 => Err(Error::not_found("its frames were deleted")),
                _ => self.0.pixels(index),
            }
        }

        fn artifacts(&self) -> Result<Vec<Artifact>> {
            self.0.artifacts()
        }

        fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
            self.0.artifact_bytes(id)
        }
    }

    /// A scan of a frame, with a pyramid in parts of more parts than a page, written in an
    /// order of their own, and a table attached after it.
    fn pyramid() -> (Arc<MemoryStore>, Id<Dataset>) {
        let store = Arc::new(MemoryStore::new(Arc::new(ManualClock::new(ORIGIN))));
        let project = store.ensure_project("Slides").unwrap().id;
        let spec = DatasetSpec::new("Mosaik", DatasetKind::Scan).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        writer
            .write(&frame(shape(), 0), record(Place::site(0)))
            .unwrap();
        let pyramid = NewArtifact::new("mosaic.dzi", ArtifactKind::Pyramid, "application/xml");
        let mut parts = writer.attach_parts(pyramid).unwrap();
        for n in (0..PAGE + 5).rev() {
            let tile = format!("mosaic_files/0/{n}_0.jpeg");
            parts.part(&tile, n.to_string().as_bytes()).unwrap();
        }
        parts.finish(b"<Image/>").unwrap();
        drop(parts);
        let table = NewArtifact::new("notes.csv", ArtifactKind::Table, "text/csv");
        writer.attach(table, b"x").unwrap();
        (store.clone(), writer.finish().unwrap().id)
    }

    #[test]
    fn an_artifacts_parts_follow_it_in_the_order_written_the_same_bytes_each_time() {
        let (store, id) = pyramid();
        let written = Archive::new(store.read(id).unwrap())
            .unwrap()
            .write(Vec::new());
        let again = Archive::new(store.read(id).unwrap())
            .unwrap()
            .write(Vec::new());
        let (written, again) = (written.unwrap(), again.unwrap());
        assert!(written == again, "the same dataset, the same bytes");
        let mut zip = zip::ZipArchive::new(Cursor::new(written)).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|n| zip.by_index(n).unwrap().name().unwrap().into_owned())
            .collect();
        let mut want = ["metadata.json", "README.txt", "frames/000000.raw"]
            .map(String::from)
            .to_vec();
        want.push("artifacts/mosaic.dzi".into());
        want.extend(
            (0..PAGE + 5)
                .rev()
                .map(|n| format!("artifacts/mosaic_files/0/{n}_0.jpeg")),
        );
        want.push("artifacts/notes.csv".into());
        assert_eq!(names, want);
        assert_eq!(
            file(&mut zip, "artifacts/mosaic_files/0/1028_0.jpeg"),
            b"1028"
        );
        assert_eq!(file(&mut zip, "artifacts/mosaic.dzi"), b"<Image/>");
        let metadata: Metadata = serde_json::from_slice(&file(&mut zip, "metadata.json")).unwrap();
        let parts: Vec<_> = metadata
            .parts
            .iter()
            .map(|p| (p.folder.as_str(), p.count))
            .collect();
        assert_eq!(parts, [("mosaic_files", PAGE as u64 + 5)]);
    }

    /// A reader whose artifacts in parts give fewer parts than they count, as a store damaged
    /// since they were written may.
    struct Short(Box<dyn DatasetReader>);

    impl DatasetReader for Short {
        fn dataset(&self) -> &Dataset {
            self.0.dataset()
        }

        fn spec(&self) -> &DatasetSpec {
            self.0.spec()
        }

        fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
            self.0.frames(from, count)
        }

        fn pixels(&self, index: u64) -> Result<Vec<u8>> {
            self.0.pixels(index)
        }

        fn artifacts(&self) -> Result<Vec<Artifact>> {
            self.0.artifacts()
        }

        fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
            self.0.artifact_bytes(id)
        }

        fn parts(&self) -> Result<Vec<Parts>> {
            self.0.parts()
        }

        fn artifact_parts(
            &self,
            id: Id<Artifact>,
            from: u64,
            count: usize,
        ) -> Result<Vec<tetera_data_api::Part>> {
            match from {
                0 => self.0.artifact_parts(id, 0, count.min(1)),
                _ => Ok(Vec::new()),
            }
        }

        fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
            self.0.artifact_part(id, name)
        }
    }

    #[test]
    fn an_artifact_with_fewer_parts_than_it_counts_stops_the_archive_which_has_no_end() {
        let (store, id) = pyramid();
        let archive = Archive::new(Box::new(Short(store.read(id).unwrap()))).unwrap();
        let mut out = Vec::new();
        let failed = archive.write(&mut out).unwrap_err().to_string();
        let counted = format!("has {} parts, but its store gives only 1", PAGE + 5);
        assert!(failed.contains(&counted), "{failed}");
        assert!(!out.windows(END.len()).any(|w| w == END), "it ended");
    }

    #[test]
    fn an_archive_the_store_cannot_finish_has_no_end() {
        let (store, id) = burst();
        let archive = Archive::new(Box::new(Fails(store.read(id).unwrap()))).unwrap();
        let mut out = Vec::new();
        let failed = archive.write(&mut out).unwrap_err();
        assert!(
            failed.to_string().contains("its frames were deleted"),
            "{failed}"
        );
        assert!(!out.is_empty(), "frame 0 was sent");
        assert!(!out.windows(END.len()).any(|w| w == END), "it ended");
        assert!(zip::ZipArchive::new(Cursor::new(out)).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_body_the_store_cannot_finish_ends_in_its_error() {
        let (store, id) = burst();
        let archive = Archive::new(Box::new(Fails(store.read(id).unwrap()))).unwrap();
        let sent = teta_wot::http::axum::body::to_bytes(archive.body(), usize::MAX).await;
        let failed = sent.expect_err("its body ended as a whole one does");
        let failed = format!("{failed:?}");
        assert!(failed.contains("its frames were deleted"), "{failed}");
    }

    #[test]
    fn a_time_is_the_zips_to_the_2_s_it_keeps_or_its_earliest() {
        let at: UtcTime = "2026-12-23T19:48:47.5Z".parse().unwrap();
        let time = zip_time(at);
        let parts = (
            time.year(),
            time.month(),
            time.day(),
            time.hour(),
            time.minute(),
        );
        assert_eq!(parts, (2026, 12, 23, 19, 48));
        assert_eq!(time.second(), 46);
        assert_eq!(zip_time(UtcTime::from_unix_nanos(0)), DateTime::default());
        assert_eq!(zip_time(ORIGIN).year(), 2026);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn its_body_is_the_whole_archive_a_chunk_at_a_time() {
        let (store, id) = burst();
        let archive = Archive::new(store.read(id).unwrap()).unwrap();
        let whole = archive.write(Vec::new()).unwrap();
        let body = Archive::new(store.read(id).unwrap()).unwrap().body();
        let sent = teta_wot::http::axum::body::to_bytes(body, usize::MAX)
            .await
            .unwrap();
        assert_eq!(sent.as_ref(), whole.as_slice());
    }

    /// A reader that counts the frames it reads, and says when it is dropped.
    struct Counted {
        reader: Box<dyn DatasetReader>,
        read: Arc<AtomicUsize>,
        dropped: std::sync::mpsc::Sender<()>,
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            let _ = self.dropped.send(());
        }
    }

    impl DatasetReader for Counted {
        fn dataset(&self) -> &Dataset {
            self.reader.dataset()
        }

        fn spec(&self) -> &DatasetSpec {
            self.reader.spec()
        }

        fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
            self.reader.frames(from, count)
        }

        fn pixels(&self, index: u64) -> Result<Vec<u8>> {
            self.read.fetch_add(1, Ordering::SeqCst);
            self.reader.pixels(index)
        }

        fn artifacts(&self) -> Result<Vec<Artifact>> {
            self.reader.artifacts()
        }

        fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
            self.reader.artifact_bytes(id)
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_download_that_stops_ends_its_thread_before_every_frame_is_read() {
        // 8 frames of 1 MiB: many more chunks than may wait to be sent.
        let store = MemoryStore::new(Arc::new(ManualClock::new(ORIGIN)));
        let project = store.ensure_project("Slides").unwrap().id;
        let big = FrameShape::new(PixelFormat::Mono8, 1024, 1024).unwrap();
        let spec = DatasetSpec::new("Big", DatasetKind::Burst).with_shape(big);
        let mut writer = store.begin(project, spec).unwrap();
        for n in 0..8 {
            writer
                .write(&frame(big, n), record(Place::burst(n)))
                .unwrap();
        }
        let id = writer.finish().unwrap().id;
        let (dropped, gone) = std::sync::mpsc::channel();
        let read = Arc::new(AtomicUsize::new(0));
        let reader = Counted {
            reader: store.read(id).unwrap(),
            read: read.clone(),
            dropped,
        };
        let mut body = Archive::new(Box::new(reader))
            .unwrap()
            .body()
            .into_data_stream();
        // The first chunk comes, and then the download stops.
        let first = std::future::poll_fn(|cx| Pin::new(&mut body).poll_next(cx)).await;
        assert_eq!(first.unwrap().unwrap().len(), CHUNK);
        drop(body);
        let ended = tokio::task::spawn_blocking(move || gone.recv_timeout(NET));
        assert!(ended.await.unwrap().is_ok(), "its thread went on");
        // 4 chunks may wait, and a fifth be filled: 1.25 MiB, so 2 frames at most.
        let read = read.load(Ordering::SeqCst);
        assert!(read <= 2, "{read} frames were read");
    }

    #[test]
    fn a_download_not_taken_holds_its_writer_back_a_few_chunks_on() {
        // 32 chunks to write, and none taken.
        let (send, sent) = mpsc::channel(WAITING);
        let watched = send.clone();
        let written = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let writer = std::thread::spawn({
            let (written, finished) = (written.clone(), finished.clone());
            move || {
                let mut chunks = Chunks {
                    send,
                    chunk: Vec::with_capacity(CHUNK),
                };
                let block = vec![7; CHUNK / 4];
                for _ in 0..128 {
                    if chunks.write_all(&block).is_err() {
                        break;
                    }
                    written.fetch_add(block.len(), Ordering::SeqCst);
                }
                finished.store(true, Ordering::SeqCst);
            }
        });
        // Until as many chunks wait as may, or the writer has sent every one.
        until("the chunks waiting, or the writer's end", || {
            watched.capacity() == 0 || finished.load(Ordering::SeqCst)
        });
        assert!(
            !finished.load(Ordering::SeqCst),
            "it sent them all, none taken"
        );
        let written = written.load(Ordering::SeqCst);
        assert!(
            written <= (WAITING + 1) * CHUNK,
            "{written} bytes were written"
        );
        // Once the download stops, so does its writer.
        drop(sent);
        writer.join().unwrap();
        assert!(finished.load(Ordering::SeqCst));
    }
}
