//! Broken on purpose (CLAUDE.md, "Tests"): stores flawed on purpose fail the contract suite.
//!
//! [`Flawed`] wraps a [`MemoryStore`] and breaks one rule of the store's, its [`Flaw`]. With
//! no flaw it passes the whole suite, so each failure below is its flaw's alone, and each
//! flaw is caught by the check that guards its rule.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use tetera_core::{ErrorKind, Frame, Id, ManualClock, Result};
use tetera_data_api::contract::{self, ORIGIN};
use tetera_data_api::{
    Artifact, Change, Dataset, DatasetReader, DatasetSpec, DatasetWriter, FrameEntry, FrameRecord,
    MemoryStore, NewArtifact, Page, Part, Parts, PartsWriter, Project, Query, Store,
};

/// The rule a [`Flawed`] store breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flaw {
    /// None: it is the memory store, wrapped.
    None,
    /// It lists the oldest first.
    ListsOldestFirst,
    /// It lists every kind, whatever the query asks.
    IgnoresKinds,
    /// It says a frame it refused was written.
    AcceptsRefusedFrames,
    /// A writer dropped before it finishes leaves its dataset being written.
    DropLeavesWriting,
    /// It forgets why a dataset was abandoned.
    ForgetsWhy,
    /// A reader sees what was written after it was opened.
    ReaderSeesLater,
    /// It says it deleted a dataset being written.
    PretendsToDeleteWhileWriting,
    /// It tells its subscribers nothing.
    TellsNothing,
    /// It keeps no artifact in parts, as a store built against 1.0 keeps none: its writer and
    /// its readers have the traits' default bodies.
    KeepsNoParts,
    /// It says a part it refused was written.
    AcceptsRefusedParts,
    /// An artifact in parts dropped before it finishes is finished.
    DropKeepsParts,
    /// Its readers find a part only by its name as it was written, case and all.
    FindsPartsByExactName,
    /// Its readers list an artifact's parts by name, not in the order they were written.
    ListsPartsByName,
}

struct Flawed {
    inner: MemoryStore,
    flaw: Flaw,
}

impl Flawed {
    fn new(flaw: Flaw, clock: &ManualClock) -> Self {
        Self {
            inner: MemoryStore::new(Arc::new(clock.clone())),
            flaw,
        }
    }
}

impl Store for Flawed {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.inner.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.inner.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.inner.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        let inner = self.inner.begin(project, spec)?;
        if self.flaw == Flaw::KeepsNoParts {
            return Ok(Box::new(PlainWriter(inner)));
        }
        Ok(Box::new(FlawedWriter {
            inner: Some(inner),
            flaw: self.flaw,
        }))
    }

    fn list(&self, query: &Query) -> Result<Page> {
        match self.flaw {
            Flaw::IgnoresKinds => self.inner.list(&Query {
                kinds: Vec::new(),
                ..query.clone()
            }),
            Flaw::ListsOldestFirst => {
                let mut page = self.inner.list(query)?;
                page.datasets.reverse();
                Ok(page)
            }
            _ => self.inner.list(query),
        }
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.inner.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        let opened = self.inner.read(id)?;
        Ok(match self.flaw {
            Flaw::ReaderSeesLater => Box::new(LiveReader {
                store: self.inner.clone(),
                opened,
            }),
            Flaw::KeepsNoParts => Box::new(PlainReader(opened)),
            Flaw::FindsPartsByExactName | Flaw::ListsPartsByName => Box::new(FlawedReader {
                inner: opened,
                flaw: self.flaw,
            }),
            _ => opened,
        })
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        match self.inner.delete(id) {
            Err(e)
                if self.flaw == Flaw::PretendsToDeleteWhileWriting
                    && e.kind() == ErrorKind::Busy =>
            {
                Ok(())
            }
            done => done,
        }
    }

    fn subscribe(&self) -> Receiver<Change> {
        match self.flaw {
            Flaw::TellsNothing => channel().1,
            _ => self.inner.subscribe(),
        }
    }
}

struct FlawedWriter {
    inner: Option<Box<dyn DatasetWriter>>,
    flaw: Flaw,
}

impl FlawedWriter {
    fn inner(&mut self) -> &mut dyn DatasetWriter {
        self.inner
            .as_deref_mut()
            .expect("the writer, until it drops")
    }
}

impl DatasetWriter for FlawedWriter {
    fn id(&self) -> Id<Dataset> {
        self.inner.as_ref().expect("the writer").id()
    }

    fn written(&self) -> u64 {
        self.inner.as_ref().expect("the writer").written()
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        let written = self.inner().written();
        match self.inner().write(frame, record) {
            Err(_) if self.flaw == Flaw::AcceptsRefusedFrames => Ok(written),
            done => done,
        }
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.inner().attach(artifact, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.inner().finish()
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        let reason = if self.flaw == Flaw::ForgetsWhy {
            ""
        } else {
            reason
        };
        self.inner().abandon(reason)
    }

    fn attach_parts<'w>(&mut self, artifact: NewArtifact) -> Result<Box<dyn PartsWriter + 'w>>
    where
        Self: 'w,
    {
        // Through the box, whose writer lives as long as it likes: through `inner()`, its
        // borrow would bound the artifact's writer.
        let writer = self.inner.as_mut().expect("the writer, until it drops");
        let inner = writer.attach_parts(artifact)?;
        Ok(Box::new(FlawedParts {
            inner,
            flaw: self.flaw,
        }))
    }
}

/// The writer of an artifact in parts of a [`Flawed`] store.
struct FlawedParts<'w> {
    inner: Box<dyn PartsWriter + 'w>,
    flaw: Flaw,
}

impl PartsWriter for FlawedParts<'_> {
    fn written(&self) -> u64 {
        self.inner.written()
    }

    fn part(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        match self.inner.part(name, bytes) {
            Err(_) if self.flaw == Flaw::AcceptsRefusedParts => Ok(()),
            done => done,
        }
    }

    fn finish(&mut self, bytes: &[u8]) -> Result<Parts> {
        self.inner.finish(bytes)
    }

    fn abandon(&mut self) -> Result<()> {
        self.inner.abandon()
    }
}

impl Drop for FlawedParts<'_> {
    fn drop(&mut self) {
        if self.flaw == Flaw::DropKeepsParts {
            // What was written is kept, as though it had finished.
            let _ = self.inner.finish(b"kept");
        }
    }
}

/// A writer built against 1.0, which keeps no artifact in parts: the trait's default bodies.
struct PlainWriter(Box<dyn DatasetWriter>);

impl DatasetWriter for PlainWriter {
    fn id(&self) -> Id<Dataset> {
        self.0.id()
    }

    fn written(&self) -> u64 {
        self.0.written()
    }

    fn write(&mut self, frame: &Frame, record: FrameRecord) -> Result<u64> {
        self.0.write(frame, record)
    }

    fn attach(&mut self, artifact: NewArtifact, bytes: &[u8]) -> Result<Artifact> {
        self.0.attach(artifact, bytes)
    }

    fn finish(&mut self) -> Result<Dataset> {
        self.0.finish()
    }

    fn abandon(&mut self, reason: &str) -> Result<Dataset> {
        self.0.abandon(reason)
    }
}

/// A reader built against 1.0, which reads no artifact in parts: the trait's default bodies.
struct PlainReader(Box<dyn DatasetReader>);

impl DatasetReader for PlainReader {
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
}

/// A reader of a [`Flawed`] store that reads parts wrongly.
struct FlawedReader {
    inner: Box<dyn DatasetReader>,
    flaw: Flaw,
}

impl DatasetReader for FlawedReader {
    fn dataset(&self) -> &Dataset {
        self.inner.dataset()
    }

    fn spec(&self) -> &DatasetSpec {
        self.inner.spec()
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        self.inner.frames(from, count)
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        self.inner.pixels(index)
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        self.inner.artifacts()
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        self.inner.artifact_bytes(id)
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        self.inner.parts()
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        if self.flaw != Flaw::ListsPartsByName {
            return self.inner.artifact_parts(id, from, count);
        }
        let mut all = self.inner.artifact_parts(id, 0, usize::MAX)?;
        all.sort_by(|a, b| a.name.cmp(&b.name));
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        Ok(all.into_iter().skip(from).take(count).collect())
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        let all = self.inner.artifact_parts(id, 0, usize::MAX)?;
        if self.flaw == Flaw::FindsPartsByExactName && !all.iter().any(|p| p.name == name) {
            return Err(tetera_core::Error::not_found(format!("no part {name:?}")));
        }
        self.inner.artifact_part(id, name)
    }
}

impl Drop for FlawedWriter {
    fn drop(&mut self) {
        if self.flaw == Flaw::DropLeavesWriting {
            // Its dataset is never told the writer is gone.
            std::mem::forget(self.inner.take());
        }
    }
}

/// A reader that reads its dataset again at each call: it sees what came after it.
struct LiveReader {
    store: MemoryStore,
    opened: Box<dyn DatasetReader>,
}

impl LiveReader {
    fn now(&self) -> Result<Box<dyn DatasetReader>> {
        self.store.read(self.opened.dataset().id)
    }
}

impl DatasetReader for LiveReader {
    fn dataset(&self) -> &Dataset {
        self.opened.dataset()
    }

    fn spec(&self) -> &DatasetSpec {
        self.opened.spec()
    }

    fn frames(&self, from: u64, count: usize) -> Result<Vec<FrameEntry>> {
        self.now()?.frames(from, count)
    }

    fn pixels(&self, index: u64) -> Result<Vec<u8>> {
        self.now()?.pixels(index)
    }

    fn artifacts(&self) -> Result<Vec<Artifact>> {
        self.now()?.artifacts()
    }

    fn artifact_bytes(&self, id: Id<Artifact>) -> Result<Vec<u8>> {
        self.now()?.artifact_bytes(id)
    }

    fn parts(&self) -> Result<Vec<Parts>> {
        self.now()?.parts()
    }

    fn artifact_parts(&self, id: Id<Artifact>, from: u64, count: usize) -> Result<Vec<Part>> {
        self.now()?.artifact_parts(id, from, count)
    }

    fn artifact_part(&self, id: Id<Artifact>, name: &str) -> Result<Vec<u8>> {
        self.now()?.artifact_part(id, name)
    }
}

/// Runs `check` on a store with `flaw`.
fn run(flaw: Flaw, check: contract::Check) {
    let clock = ManualClock::new(ORIGIN);
    check(&Flawed::new(flaw, &clock), &clock);
}

#[test]
fn the_wrapper_alone_keeps_the_contract() {
    contract::all(|clock| Flawed::new(Flaw::None, &clock));
}

#[test]
#[should_panic(expected = "the store's contract, datasets_are_listed_newest_first_in_pages")]
fn the_whole_suite_names_the_check_that_fails() {
    contract::all(|clock| Flawed::new(Flaw::ListsOldestFirst, &clock));
}

#[test]
#[should_panic(expected = "the newest first")]
fn a_store_that_lists_the_oldest_first_fails() {
    run(
        Flaw::ListsOldestFirst,
        contract::datasets_are_listed_newest_first_in_pages,
    );
}

#[test]
#[should_panic(expected = "the datasets of [Burst]")]
fn a_store_that_ignores_the_kinds_asked_for_fails() {
    run(
        Flaw::IgnoresKinds,
        contract::lists_filter_by_kind_and_project,
    );
}

#[test]
#[should_panic(expected = "a frame of another shape should be refused")]
fn a_store_that_takes_a_frame_it_refused_fails() {
    run(
        Flaw::AcceptsRefusedFrames,
        contract::frames_must_fit_their_dataset,
    );
}

#[test]
#[should_panic(expected = "a writer dropped leaves its dataset incomplete")]
fn a_store_whose_dropped_writer_leaves_its_dataset_writing_fails() {
    run(
        Flaw::DropLeavesWriting,
        contract::a_dropped_writer_leaves_its_dataset_incomplete,
    );
}

#[test]
#[should_panic(expected = "it says why")]
fn a_store_that_forgets_why_a_dataset_stopped_fails() {
    run(Flaw::ForgetsWhy, contract::an_abandoned_dataset_is_kept);
}

#[test]
#[should_panic(expected = "an early reader sees the frames written before it")]
fn a_store_whose_reader_sees_later_frames_fails() {
    run(
        Flaw::ReaderSeesLater,
        contract::a_reader_sees_the_dataset_as_it_was,
    );
}

#[test]
#[should_panic(expected = "deleting a dataset being written should be refused as busy")]
fn a_store_that_deletes_a_dataset_being_written_fails() {
    run(
        Flaw::PretendsToDeleteWhileWriting,
        contract::deleting_waits_for_the_writer_and_takes_the_results,
    );
}

#[test]
#[should_panic(expected = "each change, in order, at once")]
fn a_store_that_tells_nothing_fails() {
    run(Flaw::TellsNothing, contract::changes_are_told_in_order);
}

#[test]
#[should_panic(expected = "beginning an artifact in parts should work")]
fn a_store_that_keeps_no_parts_fails() {
    run(
        Flaw::KeepsNoParts,
        contract::an_artifact_in_parts_reads_back_as_written,
    );
}

#[test]
#[should_panic(expected = "a part's name of one file name should be refused")]
fn a_store_that_takes_a_part_it_refused_fails() {
    run(
        Flaw::AcceptsRefusedParts,
        contract::parts_must_fit_their_artifact,
    );
}

#[test]
#[should_panic(expected = "abandoned or dropped, it leaves nothing")]
fn a_store_that_keeps_an_artifact_dropped_in_parts_fails() {
    run(
        Flaw::DropKeepsParts,
        contract::an_artifact_in_parts_ends_once,
    );
}

#[test]
#[should_panic(expected = "a part found by its name, whatever its case")]
fn a_store_that_finds_a_part_by_its_exact_name_alone_fails() {
    run(
        Flaw::FindsPartsByExactName,
        contract::an_artifact_in_parts_reads_back_as_written,
    );
}

#[test]
#[should_panic(expected = "its parts, in the order written")]
fn a_store_that_lists_parts_by_name_fails() {
    run(
        Flaw::ListsPartsByName,
        contract::an_artifact_in_parts_reads_back_as_written,
    );
}

#[test]
#[should_panic(expected = "an early reader sees no later parts")]
fn a_store_whose_reader_sees_later_parts_fails() {
    run(
        Flaw::ReaderSeesLater,
        contract::an_artifact_in_parts_reads_back_as_written,
    );
}
