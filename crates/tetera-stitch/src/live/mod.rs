//! The live stitching preview (P4.05, docs/phases/m4.md): each scan being written, followed
//! through the store's changes, its frames as they come; each developed small, as a stitched
//! tile is ([`Development`](crate::develop::Development)), and placed where its stage position
//! puts it, back through the scan's camera–stage mapping
//! ([`placement::expected`](crate::placement::expected)), with no correlation; on a mosaic at
//! most [`LONGEST`] pixels on its longer side, drawn again as the scan's extent grows.
//! `tetera-api-media` serves each scan's latest drawing, `GET /api/v1/mosaics/{dataset}`.
//!
//! Ported from microscope's live preview (its `Preview`, drawn after each site of a smart scan),
//! which read every site's image again each time; this one keeps each site's tile as it comes,
//! halved to what the drawing needs, and reads only the frames the store has added since.
//!
//! | What | How |
//! |---|---|
//! | Followed | [`Live::follow`]: the store's changes, on a thread of its own. Each scan from the change that begins it; one begun before, as soon as a change or a request names it |
//! | A stack's site | Shown by one plane: the middle of its stack, as [`Scan::read`](crate::scan::Scan::read) takes it, the upper of two; again as planes come |
//! | Each tile | Developed through the calibration set the scan names, as a stitched tile is; as a capture's preview is if it names none or the host keeps no sets; kept halved ([`size`]) |
//! | Drawn | Whole, each time a site's tile comes or changes: blended as [`Mosaic`](crate::mosaic::Mosaic) blends, white where no tile is; as JPEG, with where each tile lies ([`Outline`]) |
//! | Passed by | A frame that can't be read, placed or developed: said, listed in the outline, and the mosaic goes on. A site keeps a plane it showed before |
//! | A drawing that fails | Said, and the last drawing kept: the scan goes on (microscope's) |
//! | Kept | While a scan is written, and for the last [`KEPT`] scans after they finish; forgotten when deleted |
//!
//! **Caught up when asked** ([`Live::drawing`]): a request reads what the store has added
//! since, so that a drawing fetched once the `gallery` Thing's `changed` names a frame holds
//! that frame, whatever the follower has come to.

mod preview;
mod size;

use crate::scan::Named;
use preview::Preview;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use tetera_ext_api::core::{Error, ErrorKind, Id, PointUm, Result};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Change, Dataset, DatasetKind, DatasetState, Store, What};
use tetera_store::calibration::Calibrations;

/// The most pixels a drawing has on its longer side: a scan within it is drawn as its frames
/// are, pixel for pixel, and a larger one shrunk to it (microscope's).
pub const LONGEST: u32 = 1_024;

/// How many finished scans' drawings are kept, the last to finish: a scan's drawing is kept
/// while it is written, and then until [`KEPT`] others have finished after it.
pub const KEPT: usize = 4;

/// A scan's live mosaic, as last drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The mosaic, as JPEG.
    pub jpeg: Arc<[u8]>,
    /// What it holds, and where its tiles lie.
    pub outline: Outline,
}

/// What a drawing holds, and where each of its tiles lies, in its pixels: what the Slide Scan
/// tab needs to tell a drawing from a newer one, and to outline the tiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outline {
    /// The scan's dataset.
    pub dataset: Id<Dataset>,
    /// How many of the scan's frames it holds, its first: shown, passed by, or a plane of a
    /// stack another plane shows. A newer drawing holds more.
    pub frames: u64,
    /// The drawing's width, pixels.
    pub width: u32,
    /// Its height, pixels.
    pub height: u32,
    /// Its pixels to a frame's: 1 while the scan is within [`LONGEST`] pixels, and less as it
    /// grows.
    pub scale: f64,
    /// Each site's tile, in the order of their sites.
    pub tiles: Vec<Placed>,
    /// The frames passed by, in the order they were: none drawn.
    pub passed: Vec<Passed>,
    /// The calibration set, and its version, the tiles are developed through: none if as a
    /// capture's preview is.
    pub calibration: Option<Named>,
    /// Whether the scan has finished: no frame will come.
    pub finished: bool,
}

/// A site's tile, as a drawing has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placed {
    /// The frame it shows, its number in the scan.
    pub frame: u64,
    /// Its site.
    pub site: Site,
    /// Where its top-left corner lies in the drawing, pixels across.
    pub x: f64,
    /// And pixels down.
    pub y: f64,
    /// Its width in the drawing, pixels.
    pub width: u32,
    /// Its height in the drawing, pixels.
    pub height: u32,
    /// Where the stage was, µm, as the frame's record has it.
    pub stage: PointUm,
}

/// A frame passed by: not drawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Passed {
    /// Its number in the scan.
    pub frame: u64,
    /// Why.
    pub why: String,
}

/// What the live preview says as it follows the scans, for the server's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The scan it is about, if it is about one.
    pub dataset: Option<Id<Dataset>>,
    /// Whether it is trouble, a warning: something that should have worked didn't. Otherwise
    /// it is how a scan is drawn, such as the calibration set its tiles are developed through.
    pub trouble: bool,
    /// What, in a sentence or two.
    pub text: String,
}

impl Said {
    fn trouble(dataset: Id<Dataset>, text: String) -> Self {
        Self {
            dataset: Some(dataset),
            trouble: true,
            text,
        }
    }

    fn note(dataset: Id<Dataset>, text: String) -> Self {
        Self {
            dataset: Some(dataset),
            trouble: false,
            text,
        }
    }
}

/// The live mosaics of a store's scans.
pub struct Live {
    store: Arc<dyn Store>,
    calibrations: Option<Arc<Calibrations>>,
    say: Box<dyn Fn(Said) + Send + Sync>,
    kept: Mutex<Kept>,
    following: AtomicBool,
}

/// The scans followed, and those finished, the first to finish first.
#[derive(Default)]
struct Kept {
    scans: HashMap<Id<Dataset>, Arc<Mutex<Followed>>>,
    finished: VecDeque<Id<Dataset>>,
}

/// Where a scan stands, once caught up with.
enum Caught {
    /// Still being written.
    Writing,
    /// No longer being written: complete, or stopped.
    Finished,
    /// No longer in the store.
    Gone,
}

/// One scan, followed.
enum Followed {
    /// Begun, its spec not read yet.
    New,
    /// Drawn as its frames come.
    Drawn(Box<Preview>),
    /// Never drawn, and why: it can't be placed.
    Refused(String),
}

/// Locks `mutex`, poisoned or not: a panic taking in one change leaves what it locked as it
/// was, and the preview goes on.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Live {
    /// The live mosaics of `store`'s scans, each tile developed through `calibrations`, the
    /// host's sets, or as a capture's preview is without them; telling `say` what it finds, as
    /// it finds it, with nothing of the preview's locked. Following nothing until
    /// [`Live::follow`], or until asked for a scan's drawing.
    pub fn new(
        store: Arc<dyn Store>,
        calibrations: Option<Arc<Calibrations>>,
        say: impl Fn(Said) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            calibrations,
            say: Box::new(say),
            kept: Mutex::new(Kept::default()),
            following: AtomicBool::new(false),
        })
    }

    /// Follows the store's changes from now, on a thread of its own, until the preview is
    /// dropped or the store is: each change taken in as [`Live::changed`] takes it, a panic
    /// in one said, and the next taken in. Once; called again, it does nothing. Refused, as
    /// [`ErrorKind::Internal`], if the thread can't be started.
    pub fn follow(self: &Arc<Self>) -> Result<()> {
        if self.following.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let told = self.store.subscribe();
        // The thread holds the preview only while it takes in a change, so that it ends at
        // the change after the preview is dropped, or when the store is.
        let live = Arc::downgrade(self);
        let follower = thread::Builder::new()
            .name("tetera-live-mosaics".to_owned())
            .spawn(move || {
                for change in told.iter() {
                    let Some(live) = live.upgrade() else { return };
                    live.take(&change);
                }
            });
        follower.map(drop).map_err(|e| {
            self.following.store(false, Ordering::SeqCst);
            Error::internal(format!("the live mosaics can't follow the store: {e}"))
        })
    }

    /// Takes in `change`, one the store told, catching a panic and saying it.
    fn take(&self, change: &Change) {
        let taken = panic::catch_unwind(AssertUnwindSafe(|| self.changed(change)));
        if let Err(panic) = taken {
            let what = preview::said_by(&*panic);
            (self.say)(Said {
                dataset: change.dataset,
                trouble: true,
                text: format!(
                    "The live mosaics panicked taking in a change to the store, and go on: {what}"
                ),
            });
        }
    }

    /// Takes in `change`, one the store told, as the follower does: a scan begun is followed;
    /// one written to is caught up with, followed if it is being written and wasn't; one
    /// finished is caught up with and kept among the last [`KEPT`]; one deleted is forgotten.
    /// Changes to anything but a scan are passed by.
    pub fn changed(&self, change: &Change) {
        let Some(id) = change.dataset else { return };
        if change.kind != Some(DatasetKind::Scan) {
            return;
        }
        let mut said = Vec::new();
        match change.what {
            What::Created | What::Updated => {
                let followed = match self.entry(id) {
                    Some(followed) => followed,
                    None if change.what == What::Created || self.is_written(id) => self.begin(id),
                    None => return,
                };
                match self.update(id, &followed, &mut said) {
                    Caught::Writing => {}
                    Caught::Finished => self.finish(id, &followed),
                    Caught::Gone => self.forget(id),
                }
            }
            What::Finished => {
                let Some(followed) = self.entry(id) else {
                    return;
                };
                match self.update(id, &followed, &mut said) {
                    Caught::Writing | Caught::Finished => self.finish(id, &followed),
                    Caught::Gone => self.forget(id),
                }
            }
            What::Deleted => self.forget(id),
        }
        self.tell(said);
    }

    /// Scan `dataset`'s drawing, caught up with what the store has added since: followed now
    /// if it is being written and wasn't. If it can't be caught up with, its last drawing,
    /// the trouble said. Not found, as [`ErrorKind::NotFound`], if there's no such dataset, it
    /// isn't a scan, it finished and isn't among the last [`KEPT`] to, it can't be placed, or
    /// no frame of it has been drawn yet.
    pub fn drawing(&self, dataset: Id<Dataset>) -> Result<Drawing> {
        let followed = match self.entry(dataset) {
            Some(followed) => followed,
            None => {
                let found = self.store.get(dataset)?;
                if found.kind != DatasetKind::Scan {
                    return Err(Error::not_found(format!(
                        "dataset {dataset} is a {}, not a scan: it has no live mosaic",
                        found.kind.name()
                    )));
                }
                if found.state != DatasetState::Writing {
                    return Err(Error::not_found(format!(
                        "scan {dataset} has finished, and isn't among the last {KEPT} to: its \
                         live mosaic isn't kept"
                    )));
                }
                self.begin(dataset)
            }
        };
        let mut said = Vec::new();
        let drawing = {
            let mut followed = lock(&followed);
            let finished = match self.catch_up(dataset, &mut followed, &mut said) {
                Err(e) if e.kind() == ErrorKind::NotFound => Err(e),
                Err(e) => {
                    said.push(trouble_catching_up(dataset, &e));
                    Ok(false)
                }
                Ok(finished) => Ok(finished),
            };
            finished.map(|finished| {
                if finished && let Followed::Drawn(preview) = &mut *followed {
                    preview.finish();
                }
                let drawing = match &*followed {
                    Followed::Drawn(preview) => preview.drawing().ok_or_else(|| {
                        Error::not_found(format!("scan {dataset} has no frame drawn yet"))
                    }),
                    Followed::Refused(why) => Err(Error::not_found(format!(
                        "scan {dataset} has no live mosaic: {why}"
                    ))),
                    Followed::New => Err(Error::not_found(format!(
                        "scan {dataset} has no frame drawn yet"
                    ))),
                };
                (finished, drawing)
            })
        };
        let drawing = match drawing {
            // Deleted since.
            Err(e) => {
                self.forget(dataset);
                Err(e)
            }
            Ok((finished, drawing)) => {
                if finished {
                    self.retire(dataset);
                }
                drawing
            }
        };
        self.tell(said);
        drawing
    }

    /// Scan `dataset`'s drawing as last drawn, not caught up: none if it isn't followed, or
    /// no frame of it has been drawn.
    pub fn latest(&self, dataset: Id<Dataset>) -> Option<Drawing> {
        let followed = self.entry(dataset)?;
        let followed = lock(&followed);
        match &*followed {
            Followed::Drawn(preview) => preview.drawing(),
            Followed::New | Followed::Refused(_) => None,
        }
    }

    /// The scans whose drawings it keeps: those being written, and the last [`KEPT`] to
    /// finish. In the order of their IDs.
    pub fn kept(&self) -> Vec<Id<Dataset>> {
        let mut ids: Vec<Id<Dataset>> = lock(&self.kept).scans.keys().copied().collect();
        ids.sort();
        ids
    }

    /// Scan `id`, followed.
    fn entry(&self, id: Id<Dataset>) -> Option<Arc<Mutex<Followed>>> {
        lock(&self.kept).scans.get(&id).cloned()
    }

    /// Follows scan `id`, unless it is: what follows it.
    fn begin(&self, id: Id<Dataset>) -> Arc<Mutex<Followed>> {
        let mut kept = lock(&self.kept);
        let followed = kept.scans.entry(id);
        followed
            .or_insert_with(|| Arc::new(Mutex::new(Followed::New)))
            .clone()
    }

    /// Whether dataset `id` is being written, as the store has it now.
    fn is_written(&self, id: Id<Dataset>) -> bool {
        (self.store.get(id)).is_ok_and(|d| d.state == DatasetState::Writing)
    }

    /// Catches `followed`, scan `id`, up with the store, saying in `said` if it can't.
    fn update(&self, id: Id<Dataset>, followed: &Mutex<Followed>, said: &mut Vec<Said>) -> Caught {
        let caught = self.catch_up(id, &mut lock(followed), said);
        match caught {
            Ok(false) => Caught::Writing,
            Ok(true) => Caught::Finished,
            // Deleted since: the change that says so comes after.
            Err(e) if e.kind() == ErrorKind::NotFound => Caught::Gone,
            Err(e) => {
                said.push(trouble_catching_up(id, &e));
                Caught::Writing
            }
        }
    }

    /// Reads what the store has added to scan `id` since `followed` last did, and draws it,
    /// its spec read first if it hasn't been: whether the scan is no longer being written.
    fn catch_up(
        &self,
        id: Id<Dataset>,
        followed: &mut Followed,
        said: &mut Vec<Said>,
    ) -> Result<bool> {
        match followed {
            Followed::Refused(_) => return Ok(false),
            Followed::Drawn(preview) if preview.finished() => return Ok(true),
            Followed::New | Followed::Drawn(_) => {}
        }
        let reader = self.store.read(id)?;
        if let Followed::New = followed {
            *followed = match Preview::new(reader.as_ref(), self.calibrations.as_ref()) {
                Ok((preview, notes)) => {
                    said.extend(notes);
                    Followed::Drawn(Box::new(preview))
                }
                Err(why) => {
                    said.push(Said::trouble(
                        id,
                        format!("Scan {id} has no live mosaic: {why}."),
                    ));
                    Followed::Refused(why)
                }
            };
        }
        match followed {
            Followed::Drawn(preview) => preview.catch_up(reader.as_ref(), said),
            Followed::New | Followed::Refused(_) => Ok(false),
        }
    }

    /// Scan `id` has finished: its drawing kept ([`Live::retire`]).
    fn finish(&self, id: Id<Dataset>, followed: &Mutex<Followed>) {
        if let Followed::Drawn(preview) = &mut *lock(followed) {
            preview.finish();
        }
        self.retire(id);
    }

    /// Keeps scan `id`, finished, among the last [`KEPT`] to finish, and forgets the oldest
    /// beyond them.
    fn retire(&self, id: Id<Dataset>) {
        let mut kept = lock(&self.kept);
        if !kept.scans.contains_key(&id) || kept.finished.contains(&id) {
            return;
        }
        kept.finished.push_back(id);
        while kept.finished.len() > KEPT {
            if let Some(oldest) = kept.finished.pop_front() {
                kept.scans.remove(&oldest);
            }
        }
    }

    /// Forgets scan `id`.
    fn forget(&self, id: Id<Dataset>) {
        let mut kept = lock(&self.kept);
        kept.scans.remove(&id);
        kept.finished.retain(|&f| f != id);
    }

    /// Tells `say` each of `said`, in order.
    fn tell(&self, said: Vec<Said>) {
        for said in said {
            (self.say)(said);
        }
    }
}

/// That scan `id` couldn't be caught up with, for `e`.
fn trouble_catching_up(id: Id<Dataset>, e: &Error) -> Said {
    Said::trouble(
        id,
        format!("The live mosaic of scan {id} couldn't read what the store has added: {e}"),
    )
}
