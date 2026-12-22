//! The [`Host`]: what the server gives every API crate's `things`, once, at start (ADR-0015).
//!
//! It holds the contracts' side of the instrument: the [`Registrar`] with everything the
//! extensions registered; the [`Instrument`], with the devices made, the preview's frames,
//! the store, the settings, the workflows and the log; the [`JobService`]; the clock; and
//! the data root. Beside them are what the configuration asked for each role ([`Slot`]),
//! the compute backend for people ([`Backend`]), and the [`Services`], by type: what the
//! server gives beyond the contracts, such as the acquisition, which only the crates that
//! may name its type take.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_api_core::{Backend, Host, Slot};
//! use tetera_ext_api::Registrar;
//! use tetera_ext_api::core::{Clock, ManualClock};
//! use tetera_ext_api::job::FakeJobService;
//! use tetera_ext_api::workflow::Role;
//! use tetera_ext_api::workflow::fake::FakeInstrument;
//!
//! let bench = FakeInstrument::new();
//! let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
//! let jobs = Arc::new(FakeJobService::new(clock.clone()));
//! let host = Host::builder(Arc::new(Registrar::new()), bench.instrument(), jobs, clock)
//!     .data_root("C:\\ProgramData\\Tetera")
//!     .backend(Backend::new("cpu", "no CUDA device"))
//!     .slot(Slot::missing(Role::Camera, "sim-camera", "no device `sim-camera` is registered"))
//!     .service(Arc::new(42_u32))
//!     .build();
//! assert_eq!(host.slot(Role::Camera).unwrap().kind, "sim-camera");
//! assert_eq!(host.services().get::<u32>().as_deref(), Some(&42));
//! ```

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Clock;
use tetera_ext_api::data::Store;
use tetera_ext_api::job::JobService;
use tetera_ext_api::ui::SettingsStore;
use tetera_ext_api::workflow::{Devices, Instrument, Role};

/// What every API crate is given: the instrument, assembled, and what it was assembled
/// from. Made once, by the server, with [`Host::builder`].
pub struct Host {
    registrar: Arc<Registrar>,
    instrument: Instrument,
    jobs: Arc<dyn JobService>,
    clock: Arc<dyn Clock>,
    data_root: PathBuf,
    backend: Backend,
    slots: Vec<Slot>,
    services: Services,
}

impl Host {
    /// A host of the extensions `registrar` holds, the `instrument` made of them, its
    /// `jobs` and its `clock`. The rest has defaults: no data root, the backend unknown,
    /// no role configured, and no services.
    pub fn builder(
        registrar: Arc<Registrar>,
        instrument: Instrument,
        jobs: Arc<dyn JobService>,
        clock: Arc<dyn Clock>,
    ) -> HostBuilder {
        HostBuilder {
            host: Host {
                registrar,
                instrument,
                jobs,
                clock,
                data_root: PathBuf::new(),
                backend: Backend::default(),
                slots: Vec::new(),
                services: Services::default(),
            },
        }
    }

    /// Everything the extensions registered: devices, nodes, workflows, panels and card
    /// types, each with the extension it came from.
    pub fn registrar(&self) -> &Arc<Registrar> {
        &self.registrar
    }

    /// The instrument: its devices, the preview's frames, the store, the settings, the
    /// workflows and the log.
    pub fn instrument(&self) -> &Instrument {
        &self.instrument
    }

    /// The devices made, by role: the instrument's.
    pub fn devices(&self) -> &Devices {
        &self.instrument.devices
    }

    /// Where datasets are written: the instrument's store.
    pub fn store(&self) -> &Arc<dyn Store> {
        &self.instrument.store
    }

    /// Where settings are kept, each owner's: the instrument's.
    pub fn settings(&self) -> &Arc<dyn SettingsStore> {
        &self.instrument.settings
    }

    /// The job service, with the instrument lock.
    pub fn jobs(&self) -> &Arc<dyn JobService> {
        &self.jobs
    }

    /// The clock everything's time comes from.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// The folder the instrument keeps its files in: `C:\ProgramData\Tetera` by default.
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// The compute backend, for people.
    pub fn backend(&self) -> &Backend {
        &self.backend
    }

    /// What the configuration asked for each role it names, in [`Role::ORDER`], and what
    /// came of it.
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// What the configuration asked for `role`, if it names one.
    pub fn slot(&self, role: Role) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.role == role)
    }

    /// What the server gives beyond the contracts, by type.
    pub fn services(&self) -> &Services {
        &self.services
    }
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host")
            .field("registrar", &self.registrar)
            .field("instrument", &self.instrument)
            .field("data_root", &self.data_root)
            .field("backend", &self.backend)
            .field("slots", &self.slots)
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

/// Builds a [`Host`]: [`Host::builder`].
#[must_use]
pub struct HostBuilder {
    host: Host,
}

impl HostBuilder {
    /// The folder the instrument keeps its files in.
    pub fn data_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.host.data_root = root.into();
        self
    }

    /// The compute backend, for people.
    pub fn backend(mut self, backend: Backend) -> Self {
        self.host.backend = backend;
        self
    }

    /// What the configuration asked for a role, and what came of it, in place of any the
    /// role had.
    pub fn slot(mut self, slot: Slot) -> Self {
        self.host.slots.retain(|kept| kept.role != slot.role);
        self.host.slots.push(slot);
        self.host.slots.sort_by_key(|slot| order(slot.role));
        self
    }

    /// `service`, in place of any of its type.
    pub fn service<T: Any + Send + Sync>(mut self, service: Arc<T>) -> Self {
        self.host.services.insert(service);
        self
    }

    /// The host.
    pub fn build(self) -> Host {
        self.host
    }
}

/// Where `role` comes in [`Role::ORDER`].
fn order(role: Role) -> usize {
    (Role::ORDER.iter().position(|r| *r == role)).unwrap_or(Role::ORDER.len())
}

/// The compute backend, for people: what the `system` Thing shows. The server finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backend {
    /// Its name: `cpu` or `cuda`.
    pub name: String,
    /// Why it was chosen, or what it is: "CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop
    /// GPU", or why not.
    pub why: String,
}

impl Backend {
    /// The backend `name`, chosen for `why`.
    pub fn new(name: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            why: why.into(),
        }
    }
}

impl Default for Backend {
    /// Unknown, as in a host that computes nothing.
    fn default() -> Self {
        Self::new("unknown", "no backend was given")
    }
}

/// What the configuration asked for a role, and what came of it: the device made, or why
/// none was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The role.
    pub role: Role,
    /// The kind of device the configuration names for it, as `sim-camera`.
    pub kind: String,
    /// Why no device fills it, if none does: its kind isn't registered, or making the
    /// device failed. `None` if the device was made.
    pub missing: Option<String>,
}

impl Slot {
    /// `role`, filled by a device of `kind`.
    pub fn made(role: Role, kind: impl Into<String>) -> Self {
        Self {
            role,
            kind: kind.into(),
            missing: None,
        }
    }

    /// `role`, which the configuration fills with `kind`, left empty for `why`.
    pub fn missing(role: Role, kind: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            role,
            kind: kind.into(),
            missing: Some(why.into()),
        }
    }

    /// Whether its device was made.
    pub fn is_made(&self) -> bool {
        self.missing.is_none()
    }
}

/// Services by type: what the server gives the API crates beyond the contracts. A crate
/// that may name a service's type takes it, as `tetera-api-media` takes
/// `tetera_acquire::Acquisition`; one that may not never sees it.
#[derive(Clone, Default)]
pub struct Services {
    by_type: HashMap<TypeId, Service>,
}

/// One service, and its type's name, for `Debug`.
#[derive(Clone)]
struct Service {
    name: &'static str,
    value: Arc<dyn Any + Send + Sync>,
}

impl Services {
    /// No services.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps `service`: the one of its type it replaces, if there was one.
    pub fn insert<T: Any + Send + Sync>(&mut self, service: Arc<T>) -> Option<Arc<T>> {
        let service = Service {
            name: std::any::type_name::<T>(),
            value: service,
        };
        let was = self.by_type.insert(TypeId::of::<T>(), service)?;
        was.value.downcast().ok()
    }

    /// The service of type `T`, if there is one.
    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let service = self.by_type.get(&TypeId::of::<T>())?;
        service.value.clone().downcast().ok()
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.by_type.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.by_type.is_empty()
    }
}

impl fmt::Debug for Services {
    /// The services' types, in order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<_> = self.by_type.values().map(|s| s.name).collect();
        names.sort_unstable();
        f.debug_set().entries(names).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::job::FakeJobService;
    use tetera_ext_api::workflow::fake::FakeInstrument;

    fn builder() -> HostBuilder {
        let bench = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        Host::builder(Arc::new(Registrar::new()), bench.instrument(), jobs, clock)
    }

    #[test]
    fn a_host_has_the_defaults_until_told_otherwise() {
        let host = builder().build();
        assert_eq!(host.data_root(), Path::new(""));
        assert_eq!(host.backend(), &Backend::default());
        assert!(host.slots().is_empty());
        assert!(host.services().is_empty());
        assert!(host.registrar().list().is_empty());
    }

    #[test]
    fn slots_are_kept_in_the_roles_order_one_to_a_role() {
        let host = builder()
            .slot(Slot::made(Role::Camera, "sim-camera"))
            .slot(Slot::missing(Role::Stage, "basler", "not registered"))
            .slot(Slot::made(Role::Stage, "sim-stage"))
            .build();
        let kinds: Vec<_> = host.slots().iter().map(|s| (s.role, &*s.kind)).collect();
        assert_eq!(
            kinds,
            [(Role::Stage, "sim-stage"), (Role::Camera, "sim-camera")]
        );
        assert!(host.slot(Role::Stage).unwrap().is_made());
        assert_eq!(host.slot(Role::Objective), None);
    }

    #[test]
    fn a_service_is_found_by_its_type_alone() {
        struct Acquisition(&'static str);
        let host = builder()
            .service(Arc::new(Acquisition("first")))
            .service(Arc::new(7_u64))
            .service(Arc::new(Acquisition("second")))
            .build();
        assert_eq!(host.services().len(), 2);
        assert_eq!(host.services().get::<Acquisition>().unwrap().0, "second");
        assert_eq!(host.services().get::<u64>().as_deref(), Some(&7));
        assert!(host.services().get::<u32>().is_none());
    }

    #[test]
    fn inserting_a_service_gives_back_the_one_it_replaces() {
        let mut services = Services::new();
        assert_eq!(services.insert(Arc::new(1_i32)), None);
        assert_eq!(services.insert(Arc::new(2_i32)).as_deref(), Some(&1));
        assert_eq!(format!("{services:?}"), "{\"i32\"}");
    }
}
