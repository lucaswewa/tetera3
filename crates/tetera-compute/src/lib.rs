//! Compute backends (plan §4.6): CUDA when a driver and a device are there, the CPU
//! otherwise; device buffers, pinned memory and streams; kernels compiled at first use; and
//! the twin harness, a kernel against its CPU twin.
//!
//! P1.00 made this skeleton: [`Compute::detect`], the assembly's entry point (ADR-0015),
//! which finds the CPU alone until P1.03 fills it, and the [`kernels`] modules, declared
//! empty. P1.03 fills the crate, P1.14 [`kernels::stock`] and P1.22 [`kernels::sim`].

pub mod kernels;

use std::fmt;
use std::path::{Path, PathBuf};
use tetera_core::Result;

/// The kind of backend the instrument computes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    /// The CPU.
    Cpu,
    /// CUDA, on an NVIDIA GPU.
    Cuda,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BackendKind::Cpu => "cpu",
            BackendKind::Cuda => "cuda",
        })
    }
}

/// What the instrument computes on, found once at start, and shared.
#[derive(Debug)]
pub struct Compute {
    kind: BackendKind,
    why: String,
    cache: PathBuf,
}

impl Compute {
    /// The backend this machine has, its kernels kept in `cache` once compiled: the
    /// assembly's entry point (ADR-0015), called once, at start. Until P1.03 fills it, the
    /// CPU, saying so.
    pub fn detect(cache: &Path) -> Result<Compute> {
        Ok(Compute {
            kind: BackendKind::Cpu,
            why: "the CPU: CUDA comes with P1.03".to_owned(),
            cache: cache.to_path_buf(),
        })
    }

    /// The kind of backend it is.
    pub fn kind(&self) -> BackendKind {
        self.kind
    }

    /// Why it was chosen, for the log and the `system` Thing: "CUDA on the NVIDIA GeForce
    /// RTX 3070 Ti Laptop GPU", or why not.
    pub fn why(&self) -> &str {
        &self.why
    }

    /// The folder its compiled kernels are kept in.
    pub fn cache(&self) -> &Path {
        &self.cache
    }
}
