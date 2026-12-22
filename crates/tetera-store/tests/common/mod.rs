//! What the store's tests share: a folder of a test's own, and a store in one that removes it
//! when it drops.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use tetera_core::{Clock, Id, ManualClock, Result};
use tetera_data_api::{
    Change, Dataset, DatasetReader, DatasetSpec, DatasetWriter, Page, Project, Query, Store,
};

/// A folder of the test's own, under the system's temporary folder, removed when it drops.
pub struct Scratch(PathBuf);

impl Scratch {
    /// A new folder, named `what` and a number of its own.
    pub fn new(what: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tetera-store-{what}-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        Self(dir)
    }

    /// A new folder whose path is past `past` characters, past Windows' 260: `what`'s, its
    /// path made long by folders inside it.
    pub fn long(what: &str, past: usize) -> (Self, PathBuf) {
        let scratch = Self::new(what);
        let mut deep = scratch.0.clone();
        while deep.as_os_str().len() <= past {
            deep.push("a folder to make the path longer than Windows' 260 characters");
        }
        (scratch, deep)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A store in a folder of its own, removed when it drops, after the store.
pub struct OnDisk {
    pub store: Arc<dyn Store>,
    pub root: PathBuf,
    _scratch: Scratch,
}

impl OnDisk {
    /// A store in a new folder, its times from `clock`.
    pub fn new(clock: ManualClock) -> Self {
        let scratch = Scratch::new("store");
        let root = scratch.path().join("datasets");
        Self::at(scratch, root, clock)
    }

    /// A store in `root`, in `scratch`.
    pub fn at(scratch: Scratch, root: PathBuf, clock: ManualClock) -> Self {
        let clock: Arc<dyn Clock> = Arc::new(clock);
        let store = tetera_store::open(&root, clock).expect("a store");
        Self {
            store,
            root,
            _scratch: scratch,
        }
    }

    /// Dataset `id`'s folder, in project `project`'s.
    pub fn folder(&self, project: &str, id: Id<Dataset>) -> PathBuf {
        self.root.join(project).join(id.to_string())
    }

    /// The store stopped, and started again on the same folder, its times from `clock`.
    pub fn restart(self, clock: ManualClock) -> Self {
        let Self {
            store,
            root,
            _scratch,
        } = self;
        drop(store);
        Self::at(_scratch, root, clock)
    }
}

impl Store for OnDisk {
    fn create_project(&self, name: &str) -> Result<Project> {
        self.store.create_project(name)
    }

    fn ensure_project(&self, name: &str) -> Result<Project> {
        self.store.ensure_project(name)
    }

    fn projects(&self) -> Result<Vec<Project>> {
        self.store.projects()
    }

    fn begin(&self, project: Id<Project>, spec: DatasetSpec) -> Result<Box<dyn DatasetWriter>> {
        self.store.begin(project, spec)
    }

    fn list(&self, query: &Query) -> Result<Page> {
        self.store.list(query)
    }

    fn get(&self, id: Id<Dataset>) -> Result<Dataset> {
        self.store.get(id)
    }

    fn read(&self, id: Id<Dataset>) -> Result<Box<dyn DatasetReader>> {
        self.store.read(id)
    }

    fn delete(&self, id: Id<Dataset>) -> Result<()> {
        self.store.delete(id)
    }

    fn subscribe(&self) -> Receiver<Change> {
        self.store.subscribe()
    }
}
