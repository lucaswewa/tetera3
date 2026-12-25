//! A named file mapping in the paging file (ADR-0027): the host's, made under a name of its
//! own, or a worker's view of one, opened by that name.

use std::ffi::c_void;
use std::io;
use std::ptr::{NonNull, null};
use std::sync::atomic::{AtomicU64, Ordering};
use tetera_core::{Error, Result};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_INVALID_HANDLE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, SetLastError,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};

/// The bytes of a page on x86-64. Windows takes a mapping's memory, and maps a view of it, in
/// whole pages, and lets a view run on to the end of a mapping's last page. So a mapping the
/// host makes is whole pages long, and a view past its last byte is refused.
pub const PAGE: usize = 4096;

/// The most names a new mapping tries, passing over each one taken, before it gives up.
const TRIES: usize = 1000;

/// The number in the next mapping's name.
static NEXT: AtomicU64 = AtomicU64::new(0);

mod sealed {
    pub trait Sealed {}
}

/// A sample a mapping holds: a number that any bytes of its size are.
pub trait Sample: Copy + sealed::Sealed {}

macro_rules! samples {
    ($($t:ty),+) => {$(
        impl sealed::Sealed for $t {}
        impl Sample for $t {}
    )+};
}

samples!(u8, u16, f32);

/// What a view of a mapping may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read alone. Windows faults a write to such a view, so a copy into one is refused before
    /// it is tried. A worker's input.
    Read,
    /// Read and written: the host's own view, and a worker's output.
    Write,
}

impl Access {
    /// The view's access, in Windows' words.
    fn view(self) -> FILE_MAP {
        match self {
            Self::Read => FILE_MAP_READ,
            Self::Write => FILE_MAP_WRITE,
        }
    }

    /// What it allows, in a message.
    fn word(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// A named file mapping in the paging file, and this process's view of it. The view goes when
/// this drops, and the mapping with it once no other process has it open either.
#[derive(Debug)]
pub struct Mapping {
    name: String,
    handle: HANDLE,
    view: NonNull<u8>,
    bytes: usize,
    access: Access,
}

// SAFETY: a mapping's handle and view are the whole process's, not a thread's, so any thread may
// use them and close them. Its bytes are written only through `&mut self`, and the view is
// unmapped once, when it drops.
#[allow(unsafe_code)]
unsafe impl Send for Mapping {}

// SAFETY: as for `Send`; through `&self` its bytes are only copied out, never lent.
#[allow(unsafe_code)]
unsafe impl Sync for Mapping {}

impl Mapping {
    /// A new mapping of `bytes` rounded up to whole [pages](PAGE), all zero, mapped here to read
    /// and write. Its memory is taken now, so a machine without enough says so here, not when a
    /// page is touched.
    ///
    /// Its name, `Local\tetera-<pid>-<n>`, is this process's own: a name that is taken already,
    /// by a mapping that a worker of a dead process of this number still holds, or by anything
    /// else, is passed over. This process never uses a name twice.
    pub fn create(bytes: usize) -> Result<Self> {
        let pid = std::process::id();
        let names = std::iter::repeat_with(move || {
            format!(
                "Local\\tetera-{pid}-{}",
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
        });
        Self::create_named(bytes, names)
    }

    /// The same, named by the first of `names` that isn't taken.
    pub(crate) fn create_named(
        bytes: usize,
        names: impl IntoIterator<Item = String>,
    ) -> Result<Self> {
        if bytes == 0 {
            return Err(Error::invalid_argument("a mapping of no bytes"));
        }
        let whole = bytes.checked_next_multiple_of(PAGE).ok_or_else(|| {
            Error::invalid_argument(format!(
                "a mapping of {bytes} bytes is more than a process can map"
            ))
        })?;
        let failed = |why: io::Error| {
            Error::internal(format!("a mapping of {bytes} bytes can't be made: {why}"))
        };
        let mut taken = None;
        for name in names.into_iter().take(TRIES) {
            match section(&name, whole) {
                Made::Section(handle) => {
                    return match view(handle, whole, Access::Write) {
                        Ok(view) => Ok(Self {
                            name,
                            handle,
                            view,
                            bytes: whole,
                            access: Access::Write,
                        }),
                        Err(why) => {
                            close(handle, &name);
                            Err(failed(why))
                        }
                    };
                }
                Made::Taken(why) => taken = Some(why),
                Made::Failed(why) => return Err(failed(why)),
            }
        }
        Err(Error::internal(match taken {
            Some(why) => format!(
                "a mapping of {bytes} bytes can't be made: each name it tried was taken, the last \
                 with {why}"
            ),
            None => format!("a mapping of {bytes} bytes can't be made: it had no name to try"),
        }))
    }

    /// A view of the first `bytes` of the mapping called `name`, which another process made:
    /// a worker's, opened by the name and the length its message gives. Nothing is made if no
    /// mapping has that name: [`NotFound`](tetera_core::ErrorKind::NotFound). A length past the
    /// mapping's end is [`InvalidArgument`](tetera_core::ErrorKind::InvalidArgument).
    #[allow(unsafe_code)]
    pub fn open(name: &str, bytes: usize, access: Access) -> Result<Self> {
        if bytes == 0 {
            return Err(Error::invalid_argument(format!(
                "a view of no bytes of {name}"
            )));
        }
        if name.contains('\0') {
            return Err(Error::invalid_argument(format!(
                "{name:?} can't be a mapping's name: it holds a NUL"
            )));
        }
        let wide = wide(name);
        // SAFETY: a mapping opened by its name, which ends in a NUL and outlives the call, for a
        // handle that no child inherits.
        let handle = unsafe { OpenFileMappingW(access.view(), 0, wide.as_ptr()) };
        if handle.is_null() {
            let why = io::Error::last_os_error();
            return Err(if why.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) {
                Error::not_found(format!("no mapping is called {name}"))
            } else {
                Error::internal(format!(
                    "{name} can't be opened to {}: {why}",
                    access.word()
                ))
            });
        }
        match view(handle, bytes, access) {
            Ok(view) => Ok(Self {
                name: name.to_owned(),
                handle,
                view,
                bytes,
                access,
            }),
            Err(why) => {
                close(handle, name);
                // Windows refuses a view past a mapping's last page so, and the host's mappings
                // end on one.
                Err(if why.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                    Error::invalid_argument(format!("{name} holds fewer than {bytes} bytes"))
                } else {
                    Error::internal(format!("{bytes} bytes of {name} can't be mapped: {why}"))
                })
            }
        }
    }

    /// Its name, for a worker to open it by.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many bytes this view of it holds: whole pages, for a mapping this process made.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// What this view of it may do.
    pub fn access(&self) -> Access {
        self.access
    }

    /// Where its view starts, for the tests that see it go.
    #[cfg(test)]
    pub(crate) fn at(&self) -> *const u8 {
        self.view.as_ptr().cast_const()
    }

    /// Its handle, for the tests that ask Windows who may open it.
    #[cfg(test)]
    pub(crate) fn handle(&self) -> HANDLE {
        self.handle
    }

    /// Copies `samples` in, from byte `offset`.
    pub fn write<T: Sample>(&mut self, offset: usize, samples: &[T]) -> Result<()> {
        self.copy_in(self.bytes, "mapping", offset, samples)
    }

    /// Copies samples out into `samples`, from byte `offset`.
    pub fn read<T: Sample>(&self, offset: usize, samples: &mut [T]) -> Result<()> {
        self.copy_out(self.bytes, "mapping", offset, samples)
    }

    /// Copies `samples` in, from byte `offset`, if they end within its first `end` bytes: the
    /// whole of a `what` that holds `end` bytes. A copy past it copies nothing.
    #[allow(unsafe_code)]
    pub(crate) fn copy_in<T: Sample>(
        &mut self,
        end: usize,
        what: &str,
        offset: usize,
        samples: &[T],
    ) -> Result<()> {
        if self.access == Access::Read {
            return Err(Error::invalid_argument(format!(
                "{} is mapped here to read alone: it can't be written",
                self.name
            )));
        }
        let at = self.within(end, what, offset, samples.len(), size_of::<T>())?;
        // SAFETY: `within` found the bytes inside the view, which is mapped to write; a byte copy
        // needs no alignment; and the samples are this process's own memory, never the view's,
        // as nothing is lent from it.
        unsafe {
            std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), at, size_of_val(samples));
        }
        Ok(())
    }

    /// Copies samples out into `samples`, from byte `offset`, as [`Self::copy_in`] copies in.
    #[allow(unsafe_code)]
    pub(crate) fn copy_out<T: Sample>(
        &self,
        end: usize,
        what: &str,
        offset: usize,
        samples: &mut [T],
    ) -> Result<()> {
        let at = self.within(end, what, offset, samples.len(), size_of::<T>())?;
        // SAFETY: as for `copy_in`; and any bytes are a `T`, whatever another process wrote.
        unsafe {
            std::ptr::copy_nonoverlapping(
                at.cast_const(),
                samples.as_mut_ptr().cast::<u8>(),
                size_of_val(samples),
            );
        }
        Ok(())
    }

    /// Where `count` samples of `size` bytes from byte `offset` are, if they end within its
    /// first `end` bytes.
    #[allow(unsafe_code)]
    fn within(
        &self,
        end: usize,
        what: &str,
        offset: usize,
        count: usize,
        size: usize,
    ) -> Result<*mut u8> {
        debug_assert!(end <= self.bytes, "a {what} ends within its view");
        let inside = count
            .checked_mul(size)
            .and_then(|bytes| bytes.checked_add(offset))
            .is_some_and(|last| last <= end);
        if !inside {
            return Err(Error::invalid_argument(format!(
                "{count} samples of {size} bytes from byte {offset} are past a {what} of {end} bytes"
            )));
        }
        // SAFETY: `offset` is inside the view, or at its end.
        Ok(unsafe { self.view.as_ptr().add(offset) })
    }
}

impl Drop for Mapping {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.view.as_ptr().cast::<c_void>(),
        };
        // SAFETY: the view is this mapping's, mapped once when it was made or opened, and
        // unmapped here, once. Nothing points into it: only copies went in and out.
        if unsafe { UnmapViewOfFile(view) } == 0 {
            tracing::warn!(
                "{}: its view wasn't unmapped: {}",
                self.name,
                io::Error::last_os_error()
            );
        }
        close(self.handle, &self.name);
    }
}

/// What asking Windows for a new mapping under a name gave.
enum Made {
    /// The mapping, all zero.
    Section(HANDLE),
    /// The name is taken: by another mapping, which is not this one's to use, or by another
    /// kind of object. Why.
    Taken(io::Error),
    /// None could be made: why.
    Failed(io::Error),
}

/// A new mapping of `bytes` in the paging file, called `name`.
#[allow(unsafe_code)]
fn section(name: &str, bytes: usize) -> Made {
    let wide = wide(name);
    let size = bytes as u64;
    // SAFETY: it sets this thread's last error alone, so that a call that leaves it can't be
    // read as one that found the name taken.
    unsafe { SetLastError(0) };
    // SAFETY: `INVALID_HANDLE_VALUE` asks for the paging file; no security attributes give the
    // default security, and a handle that no child inherits; `wide` is a name ending in a NUL,
    // which outlives the call.
    let handle = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            (size >> 32) as u32,
            size as u32,
            wide.as_ptr(),
        )
    };
    // SAFETY: it reads this thread's last error alone, which the call set.
    let error = unsafe { GetLastError() };
    let why = || io::Error::from_raw_os_error(error as i32);
    if handle.is_null() {
        // Another kind of object has the name, or a mapping this user may not open does.
        return match error {
            ERROR_INVALID_HANDLE | ERROR_ACCESS_DENIED => Made::Taken(why()),
            _ => Made::Failed(why()),
        };
    }
    if error == ERROR_ALREADY_EXISTS {
        // Opened rather than made: another's.
        close(handle, name);
        return Made::Taken(why());
    }
    Made::Section(handle)
}

/// A new view, of `access`, of the first `bytes` of the mapping `handle` is open for.
#[allow(unsafe_code)]
fn view(handle: HANDLE, bytes: usize, access: Access) -> io::Result<NonNull<u8>> {
    // SAFETY: `handle` is a mapping's, open for at least `access`: a new view of its first
    // `bytes`, where Windows puts it, which nothing in this process has yet.
    let view = unsafe { MapViewOfFile(handle, access.view(), 0, 0, bytes) };
    NonNull::new(view.Value.cast::<u8>()).ok_or_else(io::Error::last_os_error)
}

/// Closes `handle`, which is open and this crate's own, once; `what` it was for says so if
/// Windows won't.
#[allow(unsafe_code)]
pub(crate) fn close(handle: HANDLE, what: &str) {
    // SAFETY: `handle` is open, this crate's own, and closed here once.
    if unsafe { CloseHandle(handle) } == 0 {
        tracing::warn!(
            "{what}: its handle wasn't closed: {}",
            io::Error::last_os_error()
        );
    }
}

/// `text` as Windows' calls take it: UTF-16, ending in a NUL.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
