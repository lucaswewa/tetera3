//! What is kept, apart from how it is stored, at layer 1 (plan §4.1): projects and datasets,
//! each frame's record, the store's traits, the Gallery's card types, and an in-memory store
//! with the contract suite every store must pass. The decisions behind them are ADR-0010.
//!
//! **Frozen** at the extension API's `1.0.0-alpha.1`, by P0.14 on 2026-12-22, and at its
//! `1.0.0`, for every 1.x, by P2.23 on 2026-12-27 (ADR-0035): a 1.x may add to what this
//! crate makes public, and keeps what it has. Each change is a phase of its own, run while
//! no phase that uses it is in progress: it bumps that version, and updates every
//! implementation and caller with it (plan §7.5). It changed once in the alpha: at
//! 1.0.0-alpha.2, [`name`]'s check keeps out the device names newer Windows keeps. At
//! `1.1.0`, by P4.11 on 2026-12-31 (ADR-0047), it gained artifacts in parts: [`parts`],
//! [`PartsWriter`], and the writer's and the reader's methods for them, each with a default
//! body, so that every store built against 1.0 builds as it is.
//!
//! - [`dataset`]: projects; a dataset's kind, state and shape; what begins one, and its
//!   record in the store;
//! - [`record`]: a frame's record, beside its own metadata: the camera and its settings, the
//!   stage's position, the objective, the illumination, and its place in a burst, a stack, a
//!   scan or a sequence;
//! - [`artifact`]: files of known kinds kept with a dataset, such as its thumbnail;
//! - [`parts`]: an artifact written and read a part at a time, such as a deep-zoom pyramid;
//! - [`change`]: what a store tells its subscribers;
//! - [`store`]: [`Store`], [`DatasetWriter`], [`PartsWriter`] and [`DatasetReader`], and the
//!   rules they keep;
//! - [`card`]: how the Gallery shows a kind of dataset;
//! - [`name`]: what projects, datasets, artifacts and their parts may be called, on Windows;
//! - [`memory`]: [`MemoryStore`], for other phases' tests;
//! - [`contract`]: the suite that [`MemoryStore`] and the store on disk (P1.07) both pass.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_core::frame::{FrameLayout, FramePool, HostAllocator};
//! use tetera_core::{ManualClock, PixelFormat};
//! use tetera_data_api::{DatasetKind, DatasetSpec, DatasetState, FrameRecord, FrameShape};
//! use tetera_data_api::{MemoryStore, Store};
//!
//! let store = MemoryStore::new(Arc::new(ManualClock::default()));
//! let project = store.ensure_project("Slides")?;
//! let layout = FrameLayout::new(PixelFormat::Mono8, 64, 48)?;
//! let spec = DatasetSpec::new("Kidney", DatasetKind::Capture).with_shape(FrameShape::of(&layout));
//! let mut writer = store.begin(project.id, spec)?;
//! let frame = FramePool::new(layout, 1, &HostAllocator)?.take()?.freeze();
//! writer.write(&frame, FrameRecord::default())?;
//! let dataset = writer.finish()?;
//! assert_eq!((dataset.state, dataset.frames), (DatasetState::Complete, 1));
//! assert_eq!(store.read(dataset.id)?.pixels(0)?.len(), 64 * 48);
//! # Ok::<(), tetera_core::Error>(())
//! ```

pub mod artifact;
pub mod card;
pub mod change;
pub mod contract;
pub mod dataset;
pub mod memory;
pub mod name;
pub mod parts;
pub mod record;
pub mod store;

pub use artifact::{Artifact, ArtifactKind, NewArtifact};
pub use card::{Card, CardType, card_for};
pub use change::{Change, What};
pub use dataset::{Dataset, DatasetKind, DatasetSpec, DatasetState, FrameShape, Project};
pub use memory::MemoryStore;
pub use parts::{Part, Parts};
pub use record::{FrameEntry, FrameRecord, Place};
pub use store::{DatasetReader, DatasetWriter, Page, PartsWriter, Query, Store};
