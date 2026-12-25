//! The workers' job object (ADR-0027): every process in it ends once the host's handle to it
//! closes, so that no worker outlives the server, however the server ends (P2.11b).

use crate::mapping::close;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::ptr::null;
use tetera_core::{Error, Result};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

/// A job object for the workers. Each worker's [`Child`] is [assigned](Job::assign) to it as
/// soon as it is spawned, and every process the worker starts after that is in it too. When the
/// job drops, or the host ends without dropping it, as Windows then closes the host's handles,
/// Windows ends every process in it at once, as `TerminateProcess` would, with exit code 0.
///
/// Its handle is the host's alone: no child inherits it, as one that did would keep the job,
/// and itself, alive.
#[derive(Debug)]
pub struct Job {
    handle: HANDLE,
}

// SAFETY: a job's handle is the whole process's, not a thread's, so any thread may use it and
// close it, and Windows orders what is done to the job. It is closed once, when the job drops.
#[allow(unsafe_code)]
unsafe impl Send for Job {}

// SAFETY: as for `Send`; through `&self` processes are only put in the job and asked about.
#[allow(unsafe_code)]
unsafe impl Sync for Job {}

impl Job {
    /// A new job, empty, that ends its processes when it closes.
    #[allow(unsafe_code)]
    pub fn new() -> Result<Self> {
        let failed =
            |why: io::Error| Error::internal(format!("the workers' job can't be made: {why}"));
        // SAFETY: no security attributes give the default security, and a handle that no child
        // inherits; and no name, so no other process can open it by one.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(failed(io::Error::last_os_error()));
        }
        // Closed, ending nothing, if what follows fails.
        let job = Self { handle };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job is open, and the information is the struct of its class, of the size
        // given, read during the call alone.
        let set = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        if set == 0 {
            return Err(failed(io::Error::last_os_error()));
        }
        Ok(job)
    }

    /// Puts `child` in the job, and with it every process it starts from now on. A child that
    /// has ended already is [`NotFound`](tetera_core::ErrorKind::NotFound).
    ///
    /// Until this returns, the child runs outside the job. If it fails, the child isn't in the
    /// job: end it.
    #[allow(unsafe_code)]
    pub fn assign(&self, child: &Child) -> Result<()> {
        let process = child.as_raw_handle();
        // SAFETY: both handles are open during the call: the job's is this job's, and the
        // process's is the child's own, which it keeps open while it is borrowed here.
        if unsafe { AssignProcessToJobObject(self.handle, process) } != 0 {
            return Ok(());
        }
        let why = io::Error::last_os_error();
        // SAFETY: as above; a wait of no time only asks whether the process has ended.
        let ended = unsafe { WaitForSingleObject(process, 0) } == WAIT_OBJECT_0;
        let pid = child.id();
        Err(if ended {
            Error::not_found(format!(
                "process {pid} has ended: it can't be put in the workers' job"
            ))
        } else {
            Error::internal(format!(
                "process {pid} can't be put in the workers' job: {why}"
            ))
        })
    }

    /// Whether `child` is in the job.
    #[allow(unsafe_code)]
    pub fn holds(&self, child: &Child) -> Result<bool> {
        let mut holds = 0;
        // SAFETY: as for `assign`; and `holds` is this call's to write.
        let asked = unsafe { IsProcessInJob(child.as_raw_handle(), self.handle, &mut holds) };
        if asked == 0 {
            return Err(Error::internal(format!(
                "whether process {} is in the workers' job can't be asked: {}",
                child.id(),
                io::Error::last_os_error()
            )));
        }
        Ok(holds != 0)
    }

    /// Its handle, for the tests that ask about a process they didn't spawn.
    #[cfg(test)]
    pub(crate) fn handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for Job {
    /// Ends every process in it.
    fn drop(&mut self) {
        close(self.handle, "the workers' job");
    }
}
