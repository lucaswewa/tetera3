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
    MemoryStore, NewArtifact, Page, Project, Query, Store,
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
        if self.flaw != Flaw::ReaderSeesLater {
            return Ok(opened);
        }
        Ok(Box::new(LiveReader {
            store: self.inner.clone(),
            opened,
        }))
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
