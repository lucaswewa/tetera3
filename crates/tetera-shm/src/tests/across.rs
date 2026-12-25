//! A mapping across processes. A worker, this test binary again, opens what the host made by
//! its name and length alone, as Python's `mmap` opens one; and once both sides have let go,
//! or died, nothing is left.

use super::*;
use std::ptr::null;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE,
    SetLastError,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEM_COMMIT, MEM_MAPPED,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY, PAGE_READWRITE, UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

/// A view of a mapping as CPython's `mmap.mmap(-1, length, tagname=name, access=...)` makes one
/// on Windows: `CreateFileMappingW` of the paging file under the name, which opens the mapping
/// of that name if there is one, and makes a new one if there isn't; then `MapViewOfFile` of
/// `length` from its start. `ACCESS_READ` asks for a view to read, and the default for one to
/// write.
struct PythonView {
    handle: HANDLE,
    at: *mut u8,
    bytes: usize,
    /// Whether it opened a mapping that was there, rather than making one.
    opened: bool,
}

impl PythonView {
    #[allow(unsafe_code)]
    fn map(name: &str, bytes: usize, access: Access) -> io::Result<Self> {
        let (protect, view) = match access {
            Access::Read => (PAGE_READONLY, FILE_MAP_READ),
            Access::Write => (PAGE_READWRITE, FILE_MAP_WRITE),
        };
        let wide = crate::mapping::wide(name);
        let size = bytes as u64;
        // SAFETY: it sets this thread's last error alone.
        unsafe { SetLastError(0) };
        // SAFETY: the paging file's mapping of that name, opened or made, for a handle no child
        // inherits; `wide` ends in a NUL and outlives the call.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                protect,
                (size >> 32) as u32,
                size as u32,
                wide.as_ptr(),
            )
        };
        // SAFETY: it reads this thread's last error alone, which the call set.
        let error = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        // SAFETY: a new view of the mapping's first `bytes`, where Windows puts it.
        let at = unsafe { MapViewOfFile(handle, view, 0, 0, bytes) }.Value;
        if at.is_null() {
            let why = io::Error::last_os_error();
            // SAFETY: the handle is open, and closed here once.
            unsafe { CloseHandle(handle) };
            return Err(why);
        }
        Ok(Self {
            handle,
            at: at.cast(),
            bytes,
            opened: error == ERROR_ALREADY_EXISTS,
        })
    }

    /// Its bytes, copied out, as NumPy would read them.
    #[allow(unsafe_code)]
    fn read(&self) -> Vec<u8> {
        let mut out = vec![0; self.bytes];
        // SAFETY: the view holds `bytes`, and `out` is this process's own memory.
        unsafe { std::ptr::copy_nonoverlapping(self.at, out.as_mut_ptr(), self.bytes) };
        out
    }

    /// `bytes` copied in from its start, as NumPy would write them.
    #[allow(unsafe_code)]
    fn write(&mut self, bytes: &[u8]) {
        assert!(bytes.len() <= self.bytes);
        // SAFETY: as for `read`, into a view mapped to write.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.at, bytes.len()) };
    }
}

impl Drop for PythonView {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.at.cast(),
        };
        // SAFETY: the view and the handle are this one's, each let go here once.
        unsafe {
            UnmapViewOfFile(view);
            CloseHandle(self.handle);
        }
    }
}

/// The worker's half of a node, as a Python worker does it: `given` opened to read and `made`
/// to write, by their names and length alone, and the one's 16-bit samples inverted into the
/// other. It says the first sample and the last.
pub(super) fn invert(given: &str, made: &str, bytes: usize) {
    let input = PythonView::map(given, bytes, Access::Read).unwrap();
    let mut output = PythonView::map(made, bytes, Access::Write).unwrap();
    assert!(input.opened && output.opened, "the host's, not new ones");
    assert_eq!(
        region_at(input.at).Protect,
        PAGE_READONLY,
        "Windows keeps an input from being written"
    );
    let samples: Vec<u16> = input
        .read()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    let inverted: Vec<u8> = samples.iter().flat_map(|s| (!s).to_le_bytes()).collect();
    output.write(&inverted);
    say(&format!(
        "inverted {} {}",
        samples[0],
        samples[samples.len() - 1]
    ));
}

/// A worker that opens `name` to read, says its first three bytes, and keeps it until it is
/// ended.
pub(super) fn hold(name: &str, bytes: usize) {
    let held = Mapping::open(name, bytes, Access::Read).unwrap();
    let mut first = [0_u8; 3];
    held.read(0, &mut first).unwrap();
    say(&format!("held {} {} {}", first[0], first[1], first[2]));
    wait_forever();
}

/// What a mapping leaves in this process once it drops, seen where nothing else runs: its view
/// and its handle go, whether this process made it or opened it.
pub(super) fn closed() {
    let before = handle_count();
    let made = Mapping::create(1 << 20).unwrap();
    let at = made.at();
    assert!(mapped(at));
    assert_eq!(handle_count(), before + 1);
    let seen = Mapping::open(made.name(), 1 << 20, Access::Read).unwrap();
    let seen_at = seen.at();
    assert!(mapped(seen_at));
    assert_eq!(handle_count(), before + 2);
    drop(seen);
    assert!(!mapped(seen_at), "a worker's view goes");
    assert_eq!(handle_count(), before + 1, "and its handle");
    drop(made);
    assert!(!mapped(at), "the host's view goes");
    assert_eq!(handle_count(), before, "and its handle");
    say("closed");
}

/// Whether a view of a mapping is at `at`, in this process.
fn mapped(at: *const u8) -> bool {
    let region = region_at(at);
    region.State == MEM_COMMIT && region.Type == MEM_MAPPED
}

/// How many handles this process has open.
#[allow(unsafe_code)]
fn handle_count() -> u32 {
    let mut count = 0;
    // SAFETY: the process's own pseudo-handle, and `count` is the call's to write.
    let asked = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    assert_ne!(asked, 0, "{}", io::Error::last_os_error());
    count
}

#[test]
fn a_frame_of_20_megapixels_goes_to_a_worker_and_back_by_the_names_alone() {
    let (width, height) = (5_472_usize, 3_648);
    let frame: Vec<u16> = (0..width * height).map(|i| (i % 65_521) as u16).collect();
    let bytes = size_of_val(frame.as_slice());
    let ring = Ring::new(2).unwrap();
    let mut given = ring.take(bytes).unwrap();
    let made = ring.take(bytes).unwrap();
    given.write(0, &frame).unwrap();

    let names = format!("{} {} {bytes}", given.name(), made.name());
    let mut worker = Spawned::start(&format!("invert {names}"));
    assert_eq!(
        worker.said("inverted"),
        format!("{} {}", frame[0], frame[frame.len() - 1]),
        "what the worker read"
    );
    assert_eq!(worker.ends(), Some(0), "the worker's checks passed");
    let mut back = vec![0_u16; frame.len()];
    made.read(0, &mut back).unwrap();
    assert!(back.iter().zip(&frame).all(|(b, f)| *b == !f), "inverted");
}

#[test]
fn nothing_is_left_mapped_once_both_sides_let_go_whichever_dies_first() {
    // The host lets go first: the worker's handle keeps it, until the worker dies.
    let mut mapping = Mapping::create(1 << 20).unwrap();
    mapping.write(0, &[7_u8, 8, 9]).unwrap();
    let name = mapping.name().to_owned();
    let mut worker = Spawned::start(&format!("hold {name} {}", 1 << 20));
    assert_eq!(worker.said("held"), "7 8 9");
    drop(mapping);
    let mut kept = [0_u8; 3];
    let seen = Mapping::open(&name, 3, Access::Read).unwrap();
    seen.read(0, &mut kept).unwrap();
    assert_eq!(kept, [7, 8, 9], "kept, as it was, while the worker has it");
    drop(seen);
    worker.kill();
    let left = Mapping::open(&name, 3, Access::Read);
    assert_eq!(kind(left), Some(ErrorKind::NotFound), "left after both");

    // The worker dies first: the host's is as it was, and still its own to write.
    let mut mapping = Mapping::create(PAGE).unwrap();
    mapping.write(0, &[1_u8, 2, 3]).unwrap();
    let name = mapping.name().to_owned();
    let mut worker = Spawned::start(&format!("hold {name} {PAGE}"));
    assert_eq!(worker.said("held"), "1 2 3");
    worker.kill();
    mapping.write(3, &[4_u8]).unwrap();
    let mut bytes = [0_u8; 4];
    mapping.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, [1, 2, 3, 4]);
    drop(mapping);
    let left = Mapping::open(&name, 3, Access::Read);
    assert_eq!(kind(left), Some(ErrorKind::NotFound), "left after both");
}

#[test]
fn no_child_inherits_a_mapping() {
    let mapping = Mapping::create(PAGE).unwrap();
    let name = mapping.name().to_owned();
    // Started while the mapping is open: one that inherited its handle would keep it.
    let parked = Spawned::start("park");
    parked.said("parked");
    drop(mapping);
    let left = Mapping::open(&name, 1, Access::Read);
    assert_eq!(kind(left), Some(ErrorKind::NotFound), "a child has it");
    assert!(parked.runs());
}

#[test]
fn a_mappings_view_and_handle_go_when_it_drops() {
    let mut child = Spawned::start("closed");
    assert_eq!(child.said("closed"), "");
    assert_eq!(child.ends(), Some(0), "the child's checks passed");
}

#[test]
fn pythons_mmap_opens_the_hosts_mapping_and_makes_its_own_for_a_name_that_has_gone() {
    let mut mapping = Mapping::create(10).unwrap();
    mapping.write(0, &[5_u8; 4]).unwrap();
    let name = mapping.name().to_owned();
    let input = PythonView::map(&name, PAGE, Access::Read).unwrap();
    assert!(input.opened, "the host's");
    assert_eq!(input.read()[..4], [5; 4]);
    // A length past the mapping: Python raises `PermissionError`, Windows' error 5.
    let past = PythonView::map(&name, PAGE + 1, Access::Read)
        .err()
        .unwrap();
    assert_eq!(
        past.raw_os_error(),
        Some(ERROR_ACCESS_DENIED as i32),
        "{past}"
    );
    drop((input, mapping));
    // Once the host's has gone, the same call makes a new mapping of zeros, rather than
    // failing: so the host holds a region until the worker has answered.
    let made = PythonView::map(&name, PAGE, Access::Write).unwrap();
    assert!(!made.opened);
    assert!(made.read().iter().all(|&b| b == 0));
}
