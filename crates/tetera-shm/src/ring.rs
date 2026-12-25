//! A ring of regions for the frames in flight (ADR-0027): each a mapping of its own, held by
//! one take until it is released, and reused after that.

use crate::mapping::{Mapping, Sample};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use tetera_core::{Error, Result};

/// A ring's counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingStats {
    /// The most regions it has at once, held and kept.
    pub regions: usize,
    /// Regions taken and not yet released.
    pub held: usize,
    /// Regions released, kept with their mappings for the next take.
    pub kept: usize,
    /// Mappings it has made: a take that reused a kept region made none.
    pub made: u64,
}

#[derive(Debug)]
struct Shared {
    regions: usize,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    /// Released, for the next take they fit.
    kept: Vec<Mapping>,
    held: usize,
    made: u64,
    /// The names of the mappings let go since `gone` last took them, oldest first.
    gone: Vec<String>,
}

/// The regions for the frames in flight, at most a given number of them, each a [`Mapping`] of
/// its own. A worker has a ring of its own, so that its mappings go with it. Cloning a ring
/// shares it. Its kept mappings go when its last clone drops, and a held one when its region
/// does. [`gone`](Ring::gone) names those it let go before then, for its worker to let go too.
#[derive(Debug, Clone)]
pub struct Ring {
    shared: Arc<Shared>,
}

impl Ring {
    /// A ring of at most `regions` regions, none made yet.
    pub fn new(regions: usize) -> Result<Self> {
        if regions == 0 {
            return Err(Error::invalid_argument("a ring of no regions"));
        }
        Ok(Self {
            shared: Arc::new(Shared {
                regions,
                state: Mutex::default(),
            }),
        })
    }

    /// A region of `bytes`, held until it drops, without waiting: the smallest kept region that
    /// holds them; if none does, a new mapping, made in place of the smallest kept one once the
    /// ring has all the regions it may. With every region held, it is
    /// [`Busy`](tetera_core::ErrorKind::Busy). A region taken again holds what it held when it
    /// was released.
    pub fn take(&self, bytes: usize) -> Result<Region> {
        if bytes == 0 {
            return Err(Error::invalid_argument("a region of no bytes"));
        }
        let regions = self.shared.regions;
        let (kept, replaced) = {
            let mut state = lock(&self.shared.state);
            if state.held == regions {
                return Err(Error::busy(format!(
                    "all {regions} regions of the ring are held"
                )));
            }
            state.held += 1;
            let smallest = |least: usize| {
                let large = state.kept.iter().enumerate();
                large
                    .filter(|(_, mapping)| mapping.bytes() >= least)
                    .min_by_key(|(_, mapping)| mapping.bytes())
                    .map(|(i, _)| i)
            };
            match (smallest(bytes), smallest(0)) {
                (Some(fits), _) => (Some(state.kept.swap_remove(fits)), None),
                // No slot is empty: the kept regions fill them, each too small.
                (None, Some(least)) if state.held + state.kept.len() > regions => {
                    let replaced = state.kept.swap_remove(least);
                    state.gone.push(replaced.name().to_owned());
                    (None, Some(replaced))
                }
                (None, _) => (None, None),
            }
        };
        // The smaller one's memory goes before the larger is made, outside the lock.
        drop(replaced);
        let mapping = match kept {
            Some(mapping) => mapping,
            None => match Mapping::create(bytes) {
                Ok(mapping) => {
                    lock(&self.shared.state).made += 1;
                    mapping
                }
                Err(e) => {
                    lock(&self.shared.state).held -= 1;
                    return Err(e);
                }
            },
        };
        Ok(Region {
            mapping: Some(mapping),
            bytes,
            ring: Arc::downgrade(&self.shared),
        })
    }

    /// The names of the mappings it has let go since it was last asked, oldest first, each
    /// named once: a kept region's, whose place a larger mapping took, and each region's that
    /// was [given up](Region::discard). A worker that keeps its views from frame to frame may
    /// still have them open, and a mapping's memory goes only once its views do, so its host
    /// tells the worker to let each go. The names wait here until asked for. What goes as the
    /// ring itself drops, or after, is never named.
    pub fn gone(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.shared.state).gone)
    }

    /// Its counts now.
    pub fn stats(&self) -> RingStats {
        let state = lock(&self.shared.state);
        RingStats {
            regions: self.shared.regions,
            held: state.held,
            kept: state.kept.len(),
            made: state.made,
        }
    }
}

/// A region a [`Ring`] lent: a mapping that holds at least its bytes, which no other take gets
/// while this is held. When it drops, it is released to its ring for the next take.
///
/// Release a region that a worker was given only once the worker has answered, or has ended. A
/// worker that might still write it, as one whose answer never came might, is waited for, or
/// the region is [given up](Region::discard) instead.
#[derive(Debug)]
pub struct Region {
    /// Its mapping, until it drops or is given up.
    mapping: Option<Mapping>,
    bytes: usize,
    ring: Weak<Shared>,
}

impl Region {
    /// Its mapping's name, for a worker to open it by.
    pub fn name(&self) -> &str {
        self.mapping().name()
    }

    /// How many bytes it holds: those it was taken for, within which it copies. A worker opens
    /// it for as many, or for its [capacity](Region::capacity).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many bytes its mapping holds: whole pages, at least its bytes, and the same each time
    /// the region is taken. A worker that keeps its view from frame to frame opens it for these,
    /// so that the view holds whatever the region is taken for next.
    pub fn capacity(&self) -> usize {
        self.mapping().bytes()
    }

    /// Copies `samples` in, from byte `offset`, within its bytes.
    pub fn write<T: Sample>(&mut self, offset: usize, samples: &[T]) -> Result<()> {
        let bytes = self.bytes;
        let mapping = self.mapping.as_mut().expect(HAS);
        mapping.copy_in(bytes, "region", offset, samples)
    }

    /// Copies samples out into `samples`, from byte `offset`, within its bytes.
    pub fn read<T: Sample>(&self, offset: usize, samples: &mut [T]) -> Result<()> {
        self.mapping()
            .copy_out(self.bytes, "region", offset, samples)
    }

    /// Gives it up rather than releasing it: its mapping goes, once any worker that has it open
    /// lets it go too, and its ring makes another in its place.
    pub fn discard(mut self) {
        let mapping = self.mapping.take().expect(HAS);
        if let Some(shared) = self.ring.upgrade() {
            let mut state = lock(&shared.state);
            state.held -= 1;
            state.gone.push(mapping.name().to_owned());
        }
        // Its memory goes here, outside the lock.
        drop(mapping);
    }

    fn mapping(&self) -> &Mapping {
        self.mapping.as_ref().expect(HAS)
    }
}

/// Why a region has its mapping.
const HAS: &str = "a region has its mapping until it drops or is given up";

impl Drop for Region {
    fn drop(&mut self) {
        let Some(mapping) = self.mapping.take() else {
            return;
        };
        if let Some(shared) = self.ring.upgrade() {
            let mut state = lock(&shared.state);
            state.held -= 1;
            state.kept.push(mapping);
        }
        // With its ring gone, its memory goes with it, here.
    }
}

/// The ring's state, even if a thread panicked holding it: each change to it is whole before
/// anything that could panic.
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
