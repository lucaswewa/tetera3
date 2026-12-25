//! Shared memory on Windows, L2 (P2.08, ADR-0027): frames that a worker process reads without
//! a copy, and the workers' job object, which no worker outlives.
//!
//! - **A [`Mapping`]** is a named file mapping in the paging file, made by the host with a name
//!   of its own in the session's `Local\` namespace, `Local\tetera-<pid>-<n>`. Its memory is
//!   taken as it is made, in whole pages, so a machine without enough says so then, not when a
//!   page is touched.
//! - **A worker opens it by its name and its length alone,** which the protocol's messages give
//!   it (P2.11), beside the frame's layout: Python with `mmap.mmap(-1, length, tagname=name)`, an
//!   input with `access=mmap.ACCESS_READ`, which Windows itself keeps from being written; Rust
//!   with [`Mapping::open`]. A length past the mapping's end is refused.
//! - **It goes once both sides have closed it, or died.** Windows takes a mapping's name away with
//!   its last handle, and closes a process's handles as the process ends, however it ends. So a
//!   server that is killed leaves nothing to clear at its next start, and no child inherits a
//!   handle that would keep a mapping alive.
//! - **Only copies go in and out here,** never a reference: another process maps the same bytes,
//!   so Rust can't promise that they keep still. The protocol keeps the two sides from using a
//!   region at the same time.
//! - **A [`Ring`]** holds the regions for the frames in flight. [`Ring::take`] gives a
//!   [`Region`]: a mapping of at least the bytes asked for, which no other take gets until it is
//!   released, when it drops, and which is reused after that. With every region held, a take is
//!   [`Busy`](tetera_core::ErrorKind::Busy), as a frame pool's is (ADR-0006). A worker that keeps
//!   a region's view from frame to frame opens it for its [`capacity`](Region::capacity), and
//!   lets go of each mapping that [`Ring::gone`] names.
//! - **A [`Job`]** is the workers' job object. A worker's `Child` assigned to it ends, with every
//!   process the worker started, once the job drops or the host ends, however the host ends
//!   (P2.11b). It is here, as `tetera-ext-python` may have no unsafe code.
//!
//! ```
//! use tetera_shm::{Access, Mapping, Ring};
//!
//! let ring = Ring::new(4)?;
//! let mut given = ring.take(6)?;
//! given.write(0, &[1_u16, 2, 3])?;
//! // A worker opens it by the name and the length the message to it gives.
//! let seen = Mapping::open(given.name(), given.bytes(), Access::Read)?;
//! let mut samples = [0_u16; 3];
//! seen.read(0, &mut samples)?;
//! assert_eq!(samples, [1, 2, 3]);
//! # Ok::<(), tetera_core::Error>(())
//! ```

mod job;
mod mapping;
mod ring;

pub use job::Job;
pub use mapping::{Access, Mapping, PAGE, Sample};
pub use ring::{Region, Ring, RingStats};

#[cfg(test)]
mod tests;
