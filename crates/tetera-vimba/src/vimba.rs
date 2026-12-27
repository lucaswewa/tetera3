//! Vimba X loaded and started: [`VimbaX`], its C library, and [`Session`], VmbC started once
//! in a process and shared by everything that uses it (P0.05's spike, `vimba.rs`).
//!
//! - **One session a process.** `VmbStartup` starts VmbC, from `VmbC.xml` or from the
//!   transport layer's file or folder it is given, and `VmbShutdown` ends it and closes every
//!   camera. Vimba X's release notes advise one session in a process's life, as starting
//!   and stopping it often can make cameras fail to open. So [`VimbaX::start`] gives the
//!   session already started, while anything holds it, and refuses one with other transport
//!   layers.
//! - **The camera discovery event.** VmbC says on its own handle when a camera it knows goes
//!   missing or can't be reached. A session listens for it while any camera of its is open,
//!   and tells that camera's [`Lost`]: each camera's listener is let go as it closes, and the
//!   event's callback is unregistered with the last. VmbC keys a callback by its handle, its
//!   event and its function, and a second registration only replaces the first's context,
//!   so the session registers one callback for all its cameras.

#![allow(unsafe_code)]

use crate::api::{
    self, FULL, Functions, Handle, IN_USE, MORE_DATA, SUCCESS, SYSTEM, TransportInfoRaw,
    VersionInfo, c, check, list,
};
use crate::load::{self, Library};
use std::ffi::{OsString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use tetera_core::{Error, ErrorKind, Result};
use tetera_genicam::{CameraInfo, Lost, one_at_a_time};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The event VmbC sends on its own handle as it finds a camera, or misses one.
const DISCOVERY: &str = "EventCameraDiscovery";

/// Whether VmbC is started in this process: from a session's `VmbStartup` until its
/// `VmbShutdown` has returned. A session whose last holder has let it go can't be found any
/// more, but may not have shut VmbC down yet: a start waits for that, on [`SHUT`].
static RUNNING: Mutex<bool> = Mutex::new(false);

/// Told as VmbC shuts down.
static SHUT: Condvar = Condvar::new();

/// Vimba X's C library, loaded.
pub struct VimbaX {
    pub(crate) f: Functions,
    path: PathBuf,
    // Kept loaded while its functions are; none for a test's fake.
    _library: Option<Library>,
}

impl std::fmt::Debug for VimbaX {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VimbaX").field("path", &self.path).finish()
    }
}

/// VmbC's API version, and its DLL's file version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryVersion {
    /// The API's, such as `1.3.2`, as `VmbVersionQuery` gives it.
    pub api: String,
    /// The DLL's, such as `1.3.2.11274`, where it has a version resource.
    pub file: Option<String>,
}

impl VimbaX {
    /// Finds and loads Vimba X's C library, as this process's environment says
    /// ([`Search::vimba`](tetera_genicam::Search::vimba)): `TETERA_VIMBA_LIBRARY`, else
    /// `VIMBA_X_HOME`'s `api\bin`, else its folder in Program Files, else `PATH`. Not
    /// installed is [`ErrorKind::NotFound`](tetera_core::ErrorKind::NotFound), saying where
    /// it looked and how to get it.
    pub fn load() -> Result<Arc<VimbaX>> {
        Self::load_from(&tetera_genicam::env)
    }

    /// As [`VimbaX::load`], with the variables `var` gives.
    pub fn load_from(var: &impl Fn(&str) -> Option<OsString>) -> Result<Arc<VimbaX>> {
        let library = Library::vimba(var)?;
        let f = Functions::load(&library)?;
        let path = library.path().to_path_buf();
        Ok(Arc::new(VimbaX {
            f,
            path,
            _library: Some(library),
        }))
    }

    /// A VmbC of a test's own: its functions, and the path it says it was loaded from.
    #[cfg(test)]
    pub(crate) fn fake(f: Functions, path: PathBuf) -> Arc<VimbaX> {
        Arc::new(VimbaX {
            f,
            path,
            _library: None,
        })
    }

    /// The library loaded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Where Vimba X is installed: the folder above `api\bin`.
    pub fn home(&self) -> PathBuf {
        let bin = self.path.parent().and_then(Path::parent);
        bin.and_then(Path::parent)
            .unwrap_or(Path::new(""))
            .to_path_buf()
    }

    /// Its API's version, and the DLL's own.
    pub fn version(&self) -> Result<LibraryVersion> {
        let mut info = VersionInfo::default();
        let size = size_of::<VersionInfo>() as u32;
        // SAFETY: `info` is a VmbVersionInfo_t of `size` bytes to write, and the query needs
        // no startup.
        let code = unsafe { (self.f.version_query)(&mut info, size) };
        check("VmbVersionQuery", code)?;
        Ok(LibraryVersion {
            api: format!("{}.{}.{}", info.major, info.minor, info.patch),
            file: load::file_version(&self.path),
        })
    }

    /// Starts Vimba X with the transport layers `VmbC.xml` names, or with the file or folder
    /// `transport` names instead; or gives the session this process has started already, if
    /// it was started as asked. One started otherwise is
    /// [`ErrorKind::Busy`](tetera_core::ErrorKind::Busy): one session a process.
    pub fn start(self: &Arc<Self>, transport: Option<&Path>) -> Result<Arc<Session>> {
        static STARTED: Mutex<Option<Weak<Session>>> = Mutex::new(None);
        let mut started = lock(&STARTED);
        if let Some(session) = started.as_ref().and_then(Weak::upgrade) {
            let same = session.vimba.path == self.path;
            if same && session.transport.as_deref() == transport {
                return Ok(session);
            }
            let with = |t: Option<&Path>| match t {
                Some(t) => format!("with {}", t.display()),
                None => "with VmbC.xml's transport layers".to_owned(),
            };
            return Err(Error::busy(format!(
                "Vimba X is started already in this process, from {} {}, and starts once a \
                 process: it can't start {}",
                session.vimba.path.display(),
                with(session.transport.as_deref()),
                with(transport),
            )));
        }
        // The last session let go may still be shutting VmbC down: it starts once that's done.
        let mut running = lock(&RUNNING);
        while *running {
            #[cfg(test)]
            crate::fake::note("VmbStartup waits for VmbShutdown");
            running = SHUT.wait(running).unwrap_or_else(PoisonError::into_inner);
        }
        let _starting = one_at_a_time();
        let path = transport.map(|path| load::wide(path.as_os_str()));
        let path = path.as_ref().map_or(std::ptr::null(), |path| path.as_ptr());
        // SAFETY: the path is null, for VmbC.xml's, or a wide string ended by a null; the
        // session's drop matches it with VmbShutdown.
        let code = unsafe { (self.f.startup)(path) };
        check("VmbStartup", code)?;
        *running = true;
        let session = Arc::new(Session {
            vimba: Arc::clone(self),
            transport: transport.map(Path::to_path_buf),
            discovery: Box::new(Discovery {
                vimba: Arc::clone(self),
                listeners: Mutex::new(Listeners::default()),
                registered: Mutex::new(false),
            }),
        });
        *started = Some(Arc::downgrade(&session));
        Ok(session)
    }
}

/// A transport layer VmbC loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    /// Its ID.
    pub id: String,
    /// Its name, such as `AVT Camera Simulator TL`.
    pub name: String,
    /// Its vendor.
    pub vendor: String,
    /// Its version.
    pub version: String,
    /// Its file.
    pub path: String,
}

/// Vimba X started, until the last of its cameras and the things that hold it have gone.
pub struct Session {
    vimba: Arc<VimbaX>,
    transport: Option<PathBuf>,
    // Boxed, as VmbC keeps its address as the discovery callback's context.
    discovery: Box<Discovery>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("vimba", &self.vimba)
            .field("transport", &self.transport)
            .finish_non_exhaustive()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        {
            let _stopping = one_at_a_time();
            // SAFETY: it matches the session's VmbStartup; nothing holds a camera any more,
            // and the discovery callback was unregistered with the last of them.
            unsafe { (self.vimba.f.shutdown)() };
        }
        *lock(&RUNNING) = false;
        SHUT.notify_all();
    }
}

impl Session {
    pub(crate) fn f(&self) -> &Functions {
        &self.vimba.f
    }

    /// The library it runs on.
    pub fn vimba(&self) -> &Arc<VimbaX> {
        &self.vimba
    }

    /// The transport layers it was started with in place of `VmbC.xml`'s, if any.
    pub fn transport(&self) -> Option<&Path> {
        self.transport.as_deref()
    }

    /// The transport layers VmbC loaded, as its handles and as text.
    fn transport_list(&self) -> Result<Vec<(Handle, Transport)>> {
        let f = self.f();
        let raw: Vec<TransportInfoRaw> =
            list("VmbTransportLayersList", |items, length, found, size| {
                // SAFETY: Vimba X is started; the list writes at most the length it's given.
                unsafe { (f.transports)(items, length, found, size) }
            })?;
        let transport = |raw: &TransportInfoRaw| {
            // SAFETY: VmbC gives null or C strings, valid while its session is.
            let text = |at| unsafe { api::text(at) };
            Transport {
                id: text(raw.id),
                name: text(raw.name),
                vendor: text(raw.vendor),
                version: text(raw.version),
                path: text(raw.path),
            }
        };
        Ok(raw.iter().map(|raw| (raw.handle, transport(raw))).collect())
    }

    /// The transport layers VmbC loaded.
    pub fn transports(&self) -> Result<Vec<Transport>> {
        Ok(self.transport_list()?.into_iter().map(|(_, t)| t).collect())
    }

    /// The Camera Simulator TL among them, or how to load it
    /// ([`ErrorKind::NotFound`](tetera_core::ErrorKind::NotFound)).
    pub fn simulator(&self) -> Result<Transport> {
        let home = self.vimba.home();
        Ok(crate::simulator::loaded(&self.transports()?, &home)?.clone())
    }

    /// The cameras Vimba X finds, each with the transport layer that found it. VmbC's list
    /// doesn't name their maker.
    pub fn cameras(&self) -> Result<Vec<CameraInfo>> {
        let transports = self.transport_list()?;
        let f = self.f();
        let raw = list("VmbCamerasList", |items, length, found, size| {
            // SAFETY: Vimba X is started; the list writes at most the length it's given.
            unsafe { (f.cameras)(items, length, found, size) }
        })?;
        let transport = |handle: Handle| {
            let found = transports.iter().find(|(h, _)| *h == handle);
            found.map(|(_, t)| t.name.clone()).unwrap_or_default()
        };
        Ok((raw.iter())
            .map(|raw| {
                // SAFETY: VmbC gives null or C strings, valid while its list is.
                let text = |at| unsafe { api::text(at) };
                CameraInfo {
                    id: text(raw.id),
                    serial: text(raw.serial),
                    vendor: String::new(),
                    model: text(raw.model),
                    name: text(raw.name),
                    transport: transport(raw.transport),
                }
            })
            .collect())
    }

    /// Opens the camera VmbC knows as `id` for full access: its handle. A camera a program
    /// holds already, this one or another, is refused by VmbC with `InUse`:
    /// [`ErrorKind::Busy`](tetera_core::ErrorKind::Busy).
    pub(crate) fn open_handle(&self, id: &str) -> Result<Handle> {
        let (name, mut handle) = (c(id), std::ptr::null_mut());
        // SAFETY: Vimba X is started, `name` is a C string, `handle` a handle to write.
        let code = unsafe { (self.f().open)(name.as_ptr(), FULL, &mut handle) };
        if code == IN_USE {
            let held = api::failed("VmbCameraOpen", code, api::error_name(code));
            return Err(Error::new(ErrorKind::Busy, held.to_string()).with_source(held));
        }
        check("VmbCameraOpen", code)?;
        Ok(handle)
    }

    /// Tells `lost` when VmbC says the camera `id` has gone, until the [`Listener`] given
    /// drops: as the camera closes.
    pub(crate) fn listen(self: &Arc<Self>, id: &str, lost: Lost) -> Listener {
        let discovery = &*self.discovery;
        let mut registered = lock(&discovery.registered);
        let token = {
            let mut listeners = lock(&discovery.listeners);
            listeners.next += 1;
            let token = listeners.next;
            listeners.each.push((token, id.to_owned(), lost));
            token
        };
        if !*registered {
            *registered = discovery.register();
        }
        Listener {
            session: Arc::clone(self),
            token,
        }
    }
}

/// The cameras listening for VmbC's discovery event.
#[derive(Default)]
struct Listeners {
    next: u64,
    each: Vec<(u64, String, Lost)>,
}

impl Listeners {
    /// Tells the listeners of the camera `id` that it has gone, if `kind` says so: VmbC's
    /// `Missing`, a camera gone from its bus, or `Unreachable`, one it can't reach.
    /// `Detected` and `Reachable` are news of a camera there. They are told with no lock
    /// held, and `Lost` never blocks.
    fn tell(listeners: &Mutex<Listeners>, id: &str, kind: &str) {
        let gone = match kind {
            "Missing" => "is missing",
            "Unreachable" => "can't be reached",
            _ => return,
        };
        let told: Vec<Lost> = (lock(listeners).each.iter())
            .filter(|(_, listens, _)| listens == id)
            .map(|(_, _, lost)| lost.clone())
            .collect();
        for lost in told {
            lost.lost(format!("Vimba X says the camera {id} {gone}"));
        }
    }
}

/// What the discovery callback is given: the library, to read the event with, and who
/// listens. The callback takes only the listeners' lock, briefly: registering and
/// unregistering it is done under a lock of its own, so that VmbC may wait for a callback
/// that runs, or run one, meanwhile.
struct Discovery {
    vimba: Arc<VimbaX>,
    listeners: Mutex<Listeners>,
    /// Whether the callback is registered.
    registered: Mutex<bool>,
}

impl Discovery {
    /// Turns VmbC's camera discovery event on, and registers its callback, with this as its
    /// context: whether it took. Without it, a camera that goes is found by the silence of
    /// its stream, as the core's keeper finds any.
    fn register(&self) -> bool {
        let f = &self.vimba.f;
        let set = |name: &str, value: &str| {
            let (name, value) = (c(name), c(value));
            // SAFETY: Vimba X is started; VmbC's own handle has the event's features, and
            // both names are C strings that outlive the call.
            let code = unsafe { (f.enum_set)(SYSTEM, name.as_ptr(), value.as_ptr()) };
            code == SUCCESS
        };
        if !(set("EventSelector", "CameraDiscovery") && set("EventNotification", "On")) {
            return false;
        }
        let event = c(DISCOVERY);
        let context = std::ptr::from_ref(self).cast_mut().cast::<c_void>();
        // SAFETY: the context is this, which the session boxes and keeps until VmbShutdown,
        // after the callback is unregistered.
        let code = unsafe { (f.register)(SYSTEM, event.as_ptr(), Some(discovered), context) };
        code == SUCCESS
    }

    /// Unregisters the callback, and turns the event off.
    fn unregister(&self) {
        let f = &self.vimba.f;
        let event = c(DISCOVERY);
        // SAFETY: Vimba X is started; the callback was registered for the event.
        let _ = unsafe { (f.unregister)(SYSTEM, event.as_ptr(), Some(discovered)) };
        let (selector, events) = (c("EventSelector"), c("CameraDiscovery"));
        // SAFETY: as in `register`.
        let _ = unsafe { (f.enum_set)(SYSTEM, selector.as_ptr(), events.as_ptr()) };
        let (notification, off) = (c("EventNotification"), c("Off"));
        // SAFETY: as in `register`.
        let _ = unsafe { (f.enum_set)(SYSTEM, notification.as_ptr(), off.as_ptr()) };
    }

    /// Lets the listener `token` go: the callback is unregistered with the last.
    fn forget(&self, token: u64) {
        let mut registered = lock(&self.registered);
        let none = {
            let mut listeners = lock(&self.listeners);
            listeners.each.retain(|(t, _, _)| *t != token);
            listeners.each.is_empty()
        };
        if none && std::mem::take(&mut *registered) {
            self.unregister();
        }
    }

    /// The text of the string feature `name` of VmbC's own handle.
    fn string(&self, name: &str) -> Option<String> {
        let f = &self.vimba.f;
        let name = c(name);
        let mut buffer = vec![0 as c_char; 512];
        loop {
            let (size, mut filled) = (buffer.len() as u32, 0);
            // SAFETY: the feature's handle is VmbC's own, `name` a C string, and VmbC writes
            // at most `size` chars, ended by a null, and the size it filled.
            let code = unsafe {
                (f.string_get)(
                    SYSTEM,
                    name.as_ptr(),
                    buffer.as_mut_ptr(),
                    size,
                    &mut filled,
                )
            };
            match code {
                SUCCESS => break,
                MORE_DATA if filled as usize > buffer.len() => {
                    buffer = vec![0 as c_char; filled as usize + 1];
                }
                _ => return None,
            }
        }
        *buffer.last_mut()? = 0;
        // SAFETY: the buffer ends with a null, so it holds a C string.
        Some(unsafe { api::text(buffer.as_ptr()) })
    }

    /// The entry of the enumeration `name` of VmbC's own handle.
    fn entry(&self, name: &str) -> Option<String> {
        let f = &self.vimba.f;
        let (name, mut value) = (c(name), std::ptr::null());
        // SAFETY: the feature's handle is VmbC's own, `name` a C string, and VmbC points
        // `value` at a string it keeps.
        let code = unsafe { (f.enum_get)(SYSTEM, name.as_ptr(), &mut value) };
        // SAFETY: VmbC's entry, a C string it keeps, or null.
        (code == SUCCESS).then(|| unsafe { api::text(value) })
    }
}

/// Where VmbC says a camera was found or missed, on a thread of its own: it reads which, and
/// why, from its own handle, and tells the camera's listeners.
unsafe extern "system" fn discovered(_handle: Handle, _name: *const c_char, context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: the context is the session's boxed `Discovery`, which lives until VmbShutdown,
    // after the callback is unregistered.
    let discovery = unsafe { &*context.cast::<Discovery>() };
    // Getting features is allowed in the callback; setting them, and opening or closing a
    // camera, isn't, and `Lost` does neither: it tells the camera's keeper.
    let (Some(id), Some(kind)) = (
        discovery.string("EventCameraDiscoveryCameraID"),
        discovery.entry("EventCameraDiscoveryType"),
    ) else {
        return;
    };
    Listeners::tell(&discovery.listeners, &id, &kind);
}

/// A camera listening for VmbC's news of its going, until it drops, as it closes.
pub(crate) struct Listener {
    session: Arc<Session>,
    token: u64,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.session.discovery.forget(self.token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// A `Lost` that records what it is told.
    fn recorder() -> (Lost, Arc<StdMutex<Vec<String>>>) {
        let said = Arc::new(StdMutex::new(Vec::new()));
        let into = said.clone();
        (Lost::new(move |why| into.lock().unwrap().push(why)), said)
    }

    #[test]
    fn a_camera_missing_or_unreachable_is_told_to_its_listeners_alone() {
        let listeners = Mutex::new(Listeners::default());
        let (one, heard_one) = recorder();
        let (two, heard_two) = recorder();
        {
            let mut each = lock(&listeners);
            each.each.push((1, "DEV_Cam1".into(), one));
            each.each.push((2, "DEV_Cam2".into(), two));
        }
        Listeners::tell(&listeners, "DEV_Cam1", "Missing");
        Listeners::tell(&listeners, "DEV_Cam2", "Detected");
        Listeners::tell(&listeners, "DEV_Cam2", "Reachable");
        Listeners::tell(&listeners, "DEV_Cam2", "Unreachable");
        Listeners::tell(&listeners, "DEV_Cam3", "Missing");
        assert_eq!(
            *heard_one.lock().unwrap(),
            ["Vimba X says the camera DEV_Cam1 is missing"]
        );
        assert_eq!(
            *heard_two.lock().unwrap(),
            ["Vimba X says the camera DEV_Cam2 can't be reached"]
        );
        // A listener let go hears nothing more.
        lock(&listeners).each.retain(|(t, _, _)| *t != 1);
        Listeners::tell(&listeners, "DEV_Cam1", "Missing");
        assert_eq!(heard_one.lock().unwrap().len(), 1);
    }
}
