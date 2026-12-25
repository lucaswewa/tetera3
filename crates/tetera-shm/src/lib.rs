//! Shared memory on Windows, L2 (P2.08, ADR-0027): named file mappings, backed by the paging
//! file, that the host writes and a worker process reads without a copy, and a ring of them
//! for the frames in flight. A Python worker opens one by its name and length, with
//! `mmap.mmap(-1, length, tagname=name)`; the name and the frames' layout travel in the
//! protocol's messages (P2.11), not in the mapping.
//!
//! And the workers' job object, which ends every process in it once the host's handle
//! closes, so that no worker outlives the server (P2.11b).
//!
//! A skeleton until P2.08 (docs/phases/m2.md).
