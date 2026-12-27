//! [`PylonSdk`]: pylon started, as `tetera-genicam`'s [`GenicamSdk`]: its cameras listed
//! from their device info, one opened by its serial number, and the cameras this process
//! holds open, which pylon's removal callback and the emulator's faults find.
//!
//! - **One open of a camera in a process.** pylon opens a camera a second time without a
//!   word, and closing the second breaks the first's grab (docs/hardware/basler.md). The
//!   core refuses a second open before it asks the SDK; [`PylonSdk`] refuses one too, so
//!   that nothing else that holds it can.
//! - **The serial number and the model** come from the device info: the emulator has no
//!   `DeviceSerialNumber`.
//! - **Its removal callback** says the camera has gone, through the [`Lost`] it was opened
//!   with, and is unregistered as the camera closes.

#![allow(unsafe_code)]

use crate::device::{Device, PylonDevice, Reach, execute, set_integer};
use crate::pylon::{EMULATOR_CLASS, Handle, Pylon, SDK, Session, name};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_ext_api::core::{Clock, Error, Result, SystemClock};
use tetera_genicam::{CameraInfo, GenicamDevice, GenicamSdk, Lost, SdkError};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held while pylon's list of cameras is read and a camera made from it: pylon makes a
/// device by its index in the last listing, which another thread's would change.
static LISTING: Mutex<()> = Mutex::new(());

/// A camera this process has open through pylon.
struct Opened {
    /// Its serial number, or its full name without one.
    key: String,
    /// Its device class.
    class: String,
    /// What its removal callback calls.
    lost: Lost,
    /// The device, for its removal callback and the emulator's faults: none until it's
    /// open.
    reach: Reach,
}

/// The cameras this process has open through pylon.
static OPEN: Mutex<Vec<Opened>> = Mutex::new(Vec::new());

/// A camera's place among those this process has open, held by its device until it
/// closes, and given up as it drops.
#[derive(Debug)]
pub(crate) struct Entry(String);

impl Entry {
    /// Takes the place of the camera `info`, opened with `lost`: `Busy` if this process has
    /// it open already, as a second open breaks the first's grab.
    fn take(info: &CameraInfo, lost: Lost) -> Result<Self> {
        let key = key(info);
        let mut open = lock(&OPEN);
        if open.iter().any(|o| o.key == key) {
            return Err(Error::busy(format!(
                "pylon's camera {key} is open already in this process, and a second open \
                 would break the first's grab"
            )));
        }
        open.push(Opened {
            key: key.clone(),
            class: info.transport.clone(),
            lost,
            reach: Reach::none(),
        });
        Ok(Self(key))
    }

    /// Records the camera `key`, now open, as `reach` reaches it, for its removal callback
    /// and the faults.
    fn opened(key: &str, reach: Reach) {
        let mut open = lock(&OPEN);
        if let Some(o) = open.iter_mut().find(|o| o.key == key) {
            o.reach = reach;
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        lock(&OPEN).retain(|o| o.key != self.0);
    }
}

/// What the camera `info` is held open by: its serial number, or pylon's full name for it
/// without one.
fn key(info: &CameraInfo) -> String {
    if info.serial.is_empty() {
        info.id.clone()
    } else {
        info.serial.clone()
    }
}

/// Where pylon says a camera has gone, on a thread of pylon's: the camera's [`Lost`] is told,
/// which never blocks.
extern "system" fn removed(device: Handle) {
    let lost = {
        let open = lock(&OPEN);
        let handle = |o: &&Opened| o.reach.handle();
        let found = open
            .iter()
            .find(|o| handle(o) == device as usize && handle(o) != 0);
        found.map(|o| o.lost.clone())
    };
    if let Some(lost) = lost {
        // Nothing unwinds into pylon.
        let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lost.lost("pylon says the camera was removed")
        }));
        drop(said);
    }
}

/// A fault pylon's camera emulator makes on request (docs/hardware/basler.md), on a camera
/// of its that this process has open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Its next frames come failed, as many as this: `ForceFailedBufferCount`, then the
    /// command `ForceFailedBuffer`.
    FailBuffers(u32),
    /// pylon calls the camera's removal callback, as for a camera unplugged: the command
    /// `FirePnPCallback`. The emulated camera stays, and goes on sending frames.
    Removal,
}

/// pylon started: its cameras, listed and opened, as the core drives them. pylon stays
/// initialised while it, or any camera it opened, is there.
pub struct PylonSdk {
    session: Arc<Session>,
    /// The device class it keeps to, if it keeps to one.
    class: Option<String>,
    /// What its cameras wait on: for a trigger, the system's clock unless it's given one.
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for PylonSdk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PylonSdk")
            .field("pylon", self.session.pylon())
            .field("class", &self.class)
            .finish()
    }
}

impl PylonSdk {
    /// pylon, loaded once in this process ([`Pylon::load`]) and started, with every camera
    /// it finds.
    pub fn start() -> Result<Self> {
        Self::with(Pylon::load()?)
    }

    /// `pylon` started, with every camera it finds.
    pub fn with(pylon: Arc<Pylon>) -> Result<Self> {
        let session = Arc::new(Session::start(&pylon)?);
        Ok(Self {
            session,
            class: None,
            clock: Arc::new(SystemClock::new()),
        })
    }

    /// pylon started, with its emulator's cameras alone, those of the device class
    /// [`EMULATOR_CLASS`]: a real camera is never listed, nor opened.
    pub fn emulated() -> Result<Self> {
        Ok(Self::start()?.only(EMULATOR_CLASS))
    }

    /// The same, keeping to cameras of the device class `class`, as pylon lists them:
    /// `BaslerUsb`, `BaslerGigE`, or [`EMULATOR_CLASS`].
    pub fn only(mut self, class: impl Into<String>) -> Self {
        self.class = Some(class.into());
        self
    }

    /// The same, its cameras waiting on `clock`, as the core's camera does.
    pub fn on(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// pylon's library.
    pub fn pylon(&self) -> &Arc<Pylon> {
        self.session.pylon()
    }

    /// The device class it keeps to, if it keeps to one.
    pub fn class(&self) -> Option<&str> {
        self.class.as_deref()
    }

    /// Makes `fault` on the emulated camera with the serial number `serial`, which this
    /// process has open: `NotFound` if it has none open by that number, and
    /// `InvalidArgument` if it is a real camera's, which makes no faults on request.
    ///
    /// The camera closes only once the fault's command is done, and the fault doesn't hold
    /// it open: the core, told by its removal callback, closes it and opens it again.
    pub fn fault(&self, serial: &str, fault: Fault) -> Result<()> {
        let gone =
            || Error::not_found(format!("pylon has no camera {serial} open in this process"));
        // The registry's lock is let go: the removal callback, which takes it, may run in
        // the command.
        let reach = faultable(serial)?;
        let pylon = self.session.pylon();
        let made = reach.with(|handle, map| match fault {
            Fault::FailBuffers(count) => {
                set_integer(pylon, map, "ForceFailedBufferCount", i64::from(count))?;
                execute(pylon, handle, "ForceFailedBuffer")
            }
            Fault::Removal => execute(pylon, handle, "FirePnPCallback"),
        });
        Ok(made.ok_or_else(gone)??)
    }

    /// Every camera pylon finds now, whatever its class, in pylon's order.
    fn list(&self) -> Result<Vec<CameraInfo>, SdkError> {
        let pylon = self.session.pylon();
        let mut count = 0;
        // SAFETY: pylon is initialised, and `count` is a size_t to write.
        let code = unsafe { (pylon.f.enumerate)(&mut count) };
        pylon.check("PylonEnumerateDevices", code)?;
        (0..count).map(|index| info(pylon, index)).collect()
    }

    /// Whether `info` is a camera of the class it keeps to.
    fn keeps(&self, info: &CameraInfo) -> bool {
        keeps(self.class.as_deref(), info)
    }
}

/// Whether `info` is a camera of `class`, if it keeps to one.
fn keeps(class: Option<&str>, info: &CameraInfo) -> bool {
    class.is_none_or(|class| info.transport == class)
}

/// The emulated camera `serial` this process has open, as a fault reaches it:
/// `NotFound` if none, and `InvalidArgument` if it is a real camera's, which makes no
/// faults on request.
fn faultable(serial: &str) -> Result<Reach> {
    let open = lock(&OPEN);
    let found = open.iter().find(|o| o.key == serial).ok_or_else(|| {
        Error::not_found(format!("pylon has no camera {serial} open in this process"))
    })?;
    if found.class != EMULATOR_CLASS {
        return Err(Error::invalid_argument(format!(
            "pylon's camera {serial} is a {}, not its emulator's: only an emulated camera \
             makes faults on request",
            found.class
        )));
    }
    Ok(found.reach.clone())
}

/// The camera at `index` of those pylon last listed, from its device info. A property it
/// hasn't reads as empty.
fn info(pylon: &Pylon, index: usize) -> Result<CameraInfo, SdkError> {
    let mut info = std::ptr::null_mut();
    // SAFETY: `index` is below the count listed; `info` is a handle to write.
    let code = unsafe { (pylon.f.info)(index, &mut info) };
    pylon.check("PylonGetDeviceInfoHandle", code)?;
    let value = |property: &str| {
        let property = name(property);
        // SAFETY: `info` is the handle pylon gave, `property` a C string, and `text` writes
        // no more than the length it's given.
        let read = pylon.text(
            "PylonDeviceInfoGetPropertyValueByName",
            |buffer, length| unsafe {
                (pylon.f.info_value)(info, property.as_ptr(), buffer, length)
            },
        );
        read.unwrap_or_default().trim().to_owned()
    };
    let serial = value("SerialNumber");
    let id = if serial.is_empty() {
        value("FullName")
    } else {
        serial.clone()
    };
    Ok(CameraInfo {
        id,
        serial,
        vendor: value("VendorName"),
        model: value("ModelName"),
        name: value("FriendlyName"),
        transport: value("DeviceClass"),
    })
}

/// Whether `found`, in a listing now, is the camera `info` is.
fn same(found: &CameraInfo, info: &CameraInfo) -> bool {
    found.id == info.id && found.transport == info.transport
}

impl GenicamSdk for PylonSdk {
    fn name(&self) -> &str {
        SDK
    }

    /// The cameras pylon finds now, of the class it keeps to.
    fn cameras(&self) -> Result<Vec<CameraInfo>> {
        let _listing = lock(&LISTING);
        let cameras = self.list()?;
        Ok(cameras.into_iter().filter(|c| self.keeps(c)).collect())
    }

    fn open(&self, camera: &CameraInfo, lost: Lost) -> Result<Box<dyn GenicamDevice>> {
        if !self.keeps(camera) {
            return Err(Error::invalid_argument(format!(
                "pylon's camera {} is a {}, and this SDK keeps to {}",
                key(camera),
                camera.transport,
                self.class.as_deref().unwrap_or("any")
            )));
        }
        let entry = Entry::take(camera, lost)?;
        let device = {
            let _listing = lock(&LISTING);
            let cameras = self.list()?;
            let index =
                (cameras.iter().position(|found| same(found, camera))).ok_or_else(|| {
                    Error::not_found(format!("pylon finds the camera {} no more", key(camera)))
                })?;
            Arc::new(Device::open(self.session.clone(), index, entry)?)
        };
        Entry::opened(&key(camera), device.reach());
        device.watch_removal(removed)?;
        let clock = self.clock.clone();
        Ok(Box::new(PylonDevice::new(device, camera.clone(), clock)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(serial: &str, class: &str) -> CameraInfo {
        CameraInfo {
            id: serial.into(),
            serial: serial.into(),
            vendor: "Basler".into(),
            model: "Emulation".into(),
            name: format!("Basler Emulation ({serial})"),
            transport: class.into(),
        }
    }

    #[test]
    fn a_camera_is_held_once_in_this_process_and_let_go_as_its_place_drops() {
        let held = camera("tetera-pylon-test-held", EMULATOR_CLASS);
        let lost = Lost::new(|_| {});
        let first = Entry::take(&held, lost.clone()).unwrap();
        let second = Entry::take(&held, lost.clone()).unwrap_err();
        assert_eq!(second.kind(), tetera_ext_api::core::ErrorKind::Busy);
        assert!(second.message().contains("open already"), "{second}");
        drop(first);
        drop(Entry::take(&held, lost).unwrap());
    }

    #[test]
    fn the_removal_callback_tells_the_camera_its_handle_is_and_no_other() {
        let said = Arc::new(Mutex::new(Vec::new()));
        let telling = said.clone();
        let lost = Lost::new(move |why| telling.lock().unwrap().push(why));
        let info = camera("tetera-pylon-test-removed", EMULATOR_CLASS);
        let entry = Entry::take(&info, lost).unwrap();
        Entry::opened(&info.serial, Reach::at(0x5EED));
        removed(0x5EE0 as Handle);
        removed(std::ptr::null_mut());
        assert!(said.lock().unwrap().is_empty(), "no other camera's");
        removed(0x5EED as Handle);
        assert_eq!(*said.lock().unwrap(), ["pylon says the camera was removed"]);
        drop(entry);
        removed(0x5EED as Handle);
        assert_eq!(said.lock().unwrap().len(), 1, "none once it has closed");
    }

    #[test]
    fn the_emulators_cameras_alone_are_kept_to_and_fault_on_request() {
        let emulated = camera("tetera-pylon-test-emulated", EMULATOR_CLASS);
        let real = camera("tetera-pylon-test-real", "BaslerUsb");
        assert!(keeps(Some(EMULATOR_CLASS), &emulated));
        assert!(
            !keeps(Some(EMULATOR_CLASS), &real),
            "a real camera is never listed"
        );
        assert!(
            keeps(None, &real) && keeps(None, &emulated),
            "any, kept to none"
        );
        let lost = Lost::new(|_| {});
        let (held, real_held) = (
            Entry::take(&emulated, lost.clone()).unwrap(),
            Entry::take(&real, lost).unwrap(),
        );
        assert!(faultable(&emulated.serial).is_ok());
        let refused = faultable(&real.serial).map(drop).unwrap_err();
        assert_eq!(
            refused.kind(),
            tetera_ext_api::core::ErrorKind::InvalidArgument
        );
        assert!(
            refused.message().contains("only an emulated camera"),
            "{refused}"
        );
        drop((held, real_held));
        let none = faultable(&emulated.serial).map(drop).unwrap_err();
        assert_eq!(none.kind(), tetera_ext_api::core::ErrorKind::NotFound);
    }

    #[test]
    fn a_camera_is_found_again_by_its_number_and_its_class() {
        let a = camera("0815-0000", EMULATOR_CLASS);
        let real = camera("0815-0000", "BaslerUsb");
        assert!(same(&a, &a.clone()));
        assert!(
            !same(&a, &real),
            "a real camera is never taken for the emulator's"
        );
        assert!(!same(&a, &camera("0815-0001", EMULATOR_CLASS)));
        let unnumbered = CameraInfo {
            id: "Basler//full-name".into(),
            serial: String::new(),
            ..a.clone()
        };
        assert_eq!(key(&unnumbered), "Basler//full-name");
        assert_eq!(key(&a), "0815-0000");
    }
}
